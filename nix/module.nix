# Turns pkg's TOML files into a NixOS configuration.
#
#   catalog  packages/catalog.toml       every app you know about, grouped in profiles
#   host     hosts/<name>/packages.toml  which profiles this machine uses (+ removed/extra)
#   inputs   the flake's inputs          for `source = "flake"` apps
#
# Everything that shapes the module's *structure* (which options get set) is read from
# the TOML files only, never from `config`, so there is no infinite recursion.
{ catalog, host, inputs ? { }, customDir ? dirOf catalog + "/custom", src }:
{ lib, pkgs, ... }:
let
  inherit (lib) elem filter concatMap unique splitString setAttrByPath;
  system = pkgs.stdenv.hostPlatform.system;

  cat = builtins.fromTOML (builtins.readFile catalog);
  hostCfg = if builtins.pathExists host then builtins.fromTOML (builtins.readFile host) else { };

  profiles = cat.profiles or { };
  specs = cat.apps or { };
  enabled = hostCfg.profiles or [ ];
  removed = hostCfg.removed or [ ];
  extra = hostCfg.extra or [ ];

  profileApps = p:
    if profiles ? ${p} then profiles.${p}.apps or [ ]
    else throw "pkg: profile '${p}' is enabled in ${toString host} but missing from ${toString catalog}";

  profileOf = n:
    let ps = filter (p: elem n (profiles.${p}.apps or [ ])) (builtins.attrNames profiles);
    in if ps == [ ] then null else builtins.head ps;

  installed = unique ((filter (n: !(elem n removed)) (concatMap profileApps enabled)) ++ extra);

  spec = n: { source = "nixpkgs"; } // (specs.${n} or { });

  mkAppImage = n: s:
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

  # The package an app installs, or null for apps that are NixOS options / flatpaks.
  pkgOf = n:
    let s = spec n; in
    if s.source == "nixpkgs" then
      lib.attrByPath (splitString "." (s.attr or n))
        (throw "pkg: '${s.attr or n}' is not in nixpkgs (app '${n}'). Try: pkg search ${n}") pkgs
    else if s.source == "flake" then
      let input = inputs.${s.input or n}
            or (throw "pkg: flake input '${s.input or n}' is missing from flake.nix (app '${n}')");
      in input.packages.${system}.${s.package or "default"}
    else if s.source == "appimage" then mkAppImage n s
    else if s.source == "custom" then import (customDir + "/${n}.nix") { inherit pkgs lib inputs; }
    else if s.source == "nixos" || s.source == "flatpak" then null
    else throw "pkg: app '${n}' has unknown source '${s.source}'";

  sourceIs = kind: n: (spec n).source == kind;

  # source = "nixos": set each listed option to true, e.g. programs.steam.enable
  optionDefs = concatMap (n: map (o: setAttrByPath (splitString "." o) true) ((spec n).enable or [ ]))
    (filter (sourceIs "nixos") installed);

  flatpaks = map (n: let s = spec n; in { appId = s.id; origin = s.origin or "flathub"; })
    (filter (sourceIs "flatpak") installed);

  packages = filter (p: p != null) (map pkgOf installed);

  # What this system was built with. pkg compares it with the TOML to show pending changes
  # and uses the store paths to tell profiled apps apart from everything else.
  state = {
    catalog = toString catalog;
    apps = lib.genAttrs installed (n:
      let s = spec n; p = pkgOf n; in {
        inherit (s) source;
        profile = profileOf n;
        path = if p == null then null else "${p}";
        pname = if p == null then null else p.pname or (lib.getName p);
        version = if p == null then null else p.version or (lib.getVersion p);
        match = s.match or [ ];
        flatpak = s.id or null;
      });
  };

  pkgBin = pkgs.callPackage (src + "/nix/package.nix") { };
in {
  config = lib.mkMerge ([
    {
      environment.systemPackages = packages ++ [ pkgBin pkgs.nh ];
      environment.etc."pkg/state.json".text = builtins.toJSON state;
      environment.pathsToLink = [ "/share/nushell" ];   # pkg's nushell completions
    }
    (lib.optionalAttrs (flatpaks != [ ]) {
      services.flatpak.enable = true;
      services.flatpak.packages = flatpaks;    # needs nix-flatpak's NixOS module
    })
  ] ++ optionDefs);
}
