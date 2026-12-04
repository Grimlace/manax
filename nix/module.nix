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

  flatpaks = map (n: let s = r.spec n; in { appId = s.id; origin = s.origin or "flathub"; })
    (filter (sourceIs "flatpak") r.systemApps);

  packages = filter (p: p != null) (map (r.pkgOf pkgs) r.systemApps);

  manaxBin = pkgs.callPackage (src + "/nix/package.nix") { };
in {
  config = lib.mkMerge ([
    {
      environment.systemPackages = packages ++ [ manaxBin ];
      environment.etc."manax/state.json".text = builtins.toJSON (r.stateFor pkgs r.systemApps);
      environment.pathsToLink = [ "/share/nushell" ];   # nushell completions (manax, ...)

      # The user profile with the ordinary apps: on PATH, in menus (XDG_DATA_DIRS), etc.
      environment.profiles = lib.mkAfter [ "$HOME/.local/state/nix/profiles/manax" ];
    }
    (if flatpaks != [ ] then {
      services.flatpak.enable = true;
      services.flatpak.packages = flatpaks;    # needs nix-flatpak's NixOS module
    } else {
      # nix-flatpak's installer service still runs with nothing declared, and fails the
      # whole switch when flathub is unreachable. Nothing to install -> don't run it.
      systemd.services.flatpak-managed-install.enable = lib.mkForce false;
    })
  ] ++ optionDefs);
}
