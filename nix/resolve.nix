# Reads manax's TOML files and works out what to install. Shared by the NixOS module
# (system part) and appsEnv (the user profile that holds ordinary apps).
#
# Two places an app can end up:
#   user profile  ~/.local/state/nix/profiles/manax: plain packages (nixpkgs, flake,
#                 appimage, custom). Changing these needs no sudo and no system rebuild.
#   system        apps that need NixOS (source = "nixos"), flatpaks, and anything
#                 marked `system = true` (e.g. apps other services must find via D-Bus).
#
# Only the TOML files decide structure (never `config`), so there's no infinite recursion.
{ lib, catalog, host, inputs ? { }, customDir ? dirOf catalog + "/custom" }:
let
  inherit (lib) elem filter concatMap unique;

  cat = builtins.fromTOML (builtins.readFile catalog);
  hostCfg = if builtins.pathExists host then builtins.fromTOML (builtins.readFile host) else { };

  profiles = cat.profiles or { };
  specs = cat.apps or { };
  removed = hostCfg.removed or [ ];

  # packages/custom/<app>.nix may be written either way:
  #   { pkgs, lib, inputs, ... }: <package>     (manax style)
  #   { stdenv, fetchurl, ... }: <derivation>   (nixpkgs style, called with callPackage;
  #                                              it may also ask for `inputs`)
  callCustom = pkgs: f:
    let args = builtins.functionArgs f;
    in if args ? pkgs then f { inherit pkgs lib inputs; }
       else pkgs.callPackage f (lib.optionalAttrs (args ? inputs) { inherit inputs; });

  profileApps = p:
    if profiles ? ${p} then profiles.${p}.apps or [ ]
    else throw "manax: profile '${p}' is enabled in ${toString host} but missing from ${toString catalog}";

  profileOf = n:
    let ps = filter (p: elem n (profiles.${p}.apps or [ ])) (builtins.attrNames profiles);
    in if ps == [ ] then null else builtins.head ps;

  installed = unique ((filter (n: !(elem n removed)) (concatMap profileApps (hostCfg.profiles or [ ])))
    ++ (hostCfg.extra or [ ]));

  spec = n: { source = "nixpkgs"; system = false; } // (specs.${n} or { });

  isSystem = n: let s = spec n; in s.system || elem s.source [ "nixos" "flatpak" ];

  # source = "nixos" with `module`: a NixOS module from a flake input (input.nixosModules.<module>)
  moduleOf = n:
    let s = spec n; input = inputs.${s.input or n}
          or (throw "manax: flake input '${s.input or n}' is missing from flake.nix (app '${n}')");
    in input.nixosModules.${s.module}
      or (throw "manax: '${s.input or n}' has no nixosModules.${s.module} (app '${n}')");
in rec {
  inherit installed spec profileOf moduleOf;

  systemApps = filter isSystem installed;
  userApps = filter (n: !(isSystem n)) installed;

  # The package an app installs, or null for NixOS-option apps and flatpaks.
  pkgOf = pkgs: n:
    let s = spec n; system = pkgs.stdenv.hostPlatform.system; in
    if s.source == "nixpkgs" then
      lib.attrByPath (lib.splitString "." (s.attr or n))
        (throw "manax: '${s.attr or n}' is not in nixpkgs (app '${n}'). Try: mx search ${n}") pkgs
    else if s.source == "flake" then
      let input = inputs.${s.input or n}
            or (throw "manax: flake input '${s.input or n}' is missing from flake.nix (app '${n}')");
      in input.packages.${system}.${s.package or "default"}
    else if s.source == "appimage" then mkAppImage pkgs n s
    else if s.source == "custom" then callCustom pkgs (import (customDir + "/${n}.nix"))
    else if s.source == "nixos" || s.source == "flatpak" then null
    else throw "manax: app '${n}' has unknown source '${s.source}'";

  mkAppImage = pkgs: n: s:
    let
      pname = n;
      version = s.version or "0";
      src = pkgs.fetchurl { inherit (s) url hash; };
      contents = pkgs.appimageTools.extractType2 { inherit pname version src; };
    in pkgs.appimageTools.wrapType2 {
      inherit pname version src;
      extraInstallCommands = ''
        for d in ${contents}/*.desktop; do
          [ -e "$d" ] || continue
          install -Dm444 "$d" -t $out/share/applications
          sed -i "s|^Exec=[^ ]*|Exec=$out/bin/${pname}|" "$out/share/applications/$(basename "$d")"
        done
        if [ -d ${contents}/usr/share/icons ]; then cp -r ${contents}/usr/share/icons $out/share/; fi
      '';
    };

  # What got built, for `mx list` (pending changes, versions, sizes, stray detection).
  stateFor = pkgs: names: {
    apps = lib.genAttrs names (n:
      let s = spec n; p = pkgOf pkgs n; in {
        inherit (s) source;
        profile = profileOf n;
        path = if p == null then null else "${p}";
        pname = if p == null then null else p.pname or (lib.getName p);
        version = if p == null then null else p.version or (lib.getVersion p);
        match = s.match or [ ];
        flatpak = s.id or null;
      });
  };
}
