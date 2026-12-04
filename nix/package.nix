{ lib, rustPlatform, installShellFiles }:
rustPlatform.buildRustPackage {
  pname = "pkg";
  version = (lib.importTOML ../Cargo.toml).package.version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [ ../Cargo.toml ../Cargo.lock ../src ];
  };
  cargoLock.lockFile = ../Cargo.lock;

  nativeBuildInputs = [ installShellFiles ];
  postInstall = ''
    installShellCompletion --cmd pkg \
      --bash <($out/bin/pkg completions bash) \
      --fish <($out/bin/pkg completions fish) \
      --zsh  <($out/bin/pkg completions zsh)
    # nushell loads files from <data dir>/nushell/vendor/autoload on startup
    $out/bin/pkg completions nushell > pkg.nu
    install -Dm444 pkg.nu $out/share/nushell/vendor/autoload/pkg.nu
  '';

  meta = {
    description = "Manage NixOS apps by profile: edits your nixos-config and rebuilds";
    mainProgram = "pkg";
  };
}
