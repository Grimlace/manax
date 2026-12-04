{
  description = "manax: manage NixOS apps by profile (edits nixos-config, then rebuilds)";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (s: f nixpkgs.legacyPackages.${s});
    in {
      packages = forAll (pkgs: { default = pkgs.callPackage ./nix/package.nix { }; });

      # In nixos-config's flake.nix:
      #   (manax.lib.module { catalog = ./packages/catalog.toml;
      #                     host = ./hosts/${name}/packages.toml; inherit inputs; })
      # Built with the system's own nixpkgs, so manax adds no second nixpkgs.
      lib.module = args: import ./nix/module.nix (args // { src = self; });

      # The user profile with ordinary apps (built by `manax`, no sudo). In nixos-config:
      #   manaxApps.<host> = manax.lib.appsEnv { pkgs = nixosConfigurations.<host>.pkgs; catalog = ...; host = ...; inherit inputs; };
      lib.appsEnv = args: import ./nix/apps.nix args;

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc rustfmt clippy rust-analyzer ];
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };
      });
    };
}
