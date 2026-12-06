# System part of manax: NixOS-option apps, flatpaks, `system = true` apps, plus manax itself.
# Ordinary apps live in the user profile built by ./apps.nix (see resolve.nix).
{ catalog, host, inputs ? { }, src, ... }@args:
{ lib, pkgs, ... }:
let
  r = import ./resolve.nix { inherit lib catalog host inputs; customDir = args.customDir or (dirOf catalog + "/custom"); };
  inherit (lib) filter concatMap splitString setAttrByPath;

  sourceIs = kind: n: (r.spec n).source == kind;

  # source = "nixos": set each listed option to true, e.g. programs.steam.enable
  optionDefs = concatMap (n: map (o: setAttrByPath (splitString "." o) true) ((r.spec n).enable or [ ]))
    (filter (sourceIs "nixos") r.systemApps);

  # source = "nixos": its module (from a flake input) and [apps.<name>.settings]
  nixosApps = filter (sourceIs "nixos") r.systemApps;
  moduleImports = map r.moduleOf (filter (n: (r.spec n) ? module) nixosApps);
  settingDefs = concatMap (n: lib.mapAttrsToList (o: v: setAttrByPath (splitString "." o) v) ((r.spec n).settings or { }))
    nixosApps;

  flatpaks = map (n: let s = r.spec n; in { appId = s.id; origin = s.origin or "flathub"; })
    (filter (sourceIs "flatpak") r.systemApps);

  packages = filter (p: p != null) (map (r.pkgOf pkgs) r.systemApps);

  manaxBin = pkgs.callPackage (src + "/nix/package.nix") { };
in {
  # Only the TOML files decide this list (never `config`), so importing is safe.
  imports = moduleImports;

  config = lib.mkMerge ([
    {
      environment.systemPackages = packages ++ [ manaxBin ];
      environment.etc."manax/state.json".text = builtins.toJSON (r.stateFor pkgs r.systemApps);
      environment.pathsToLink = [ "/share/nushell" "/share/manax" ];   # nushell completions; the agent skill

      # The user profile with the ordinary apps: on PATH, in menus (XDG_DATA_DIRS), etc.
      environment.profiles = lib.mkAfter [ "$HOME/.local/state/nix/profiles/manax" ];

      # AppImages: a finished *.AppImage download in ~/Downloads moves to ~/AppImages and
      # gets a launcher entry; adding/deleting files in ~/AppImages updates the entries.
      systemd.user.paths.manax-appimages = {
        description = "Watch for AppImages to add to the app launcher";
        wantedBy = [ "default.target" ];
        pathConfig = {
          PathChanged = [ "%h/Downloads" "%h/AppImages" ];
          MakeDirectory = true;
        };
      };
      systemd.user.services.manax-appimages = {
        description = "Move AppImage downloads to ~/AppImages and update launcher entries";
        wantedBy = [ "default.target" ];   # also once at login, for anything that came in meanwhile
        serviceConfig = {
          Type = "oneshot";
          ExecStart = "${manaxBin}/bin/manax appimage sync --quiet";
        };
      };
    }
    (if flatpaks != [ ] then {
      services.flatpak.enable = true;
      services.flatpak.packages = flatpaks;    # needs nix-flatpak's NixOS module
      # The installer is a oneshot, so the switch would wait (silently) until every
      # flatpak and runtime is downloaded. Let the switch finish; `mx` shows the
      # installer's progress afterwards instead.
      systemd.services.flatpak-managed-install.serviceConfig.Type = lib.mkForce "exec";
    } else {
      # nix-flatpak's installer service still runs with nothing declared, and fails the
      # whole switch when flathub is unreachable. Nothing to install -> don't run it.
      systemd.services.flatpak-managed-install.enable = lib.mkForce false;
    })
  ] ++ optionDefs ++ settingDefs);
}
