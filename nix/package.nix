{ lib, rustPlatform, installShellFiles, makeWrapper, squashfsTools, curl }:
rustPlatform.buildRustPackage {
  pname = "manax";
  version = (lib.importTOML ../Cargo.toml).package.version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [ ../Cargo.toml ../Cargo.lock ../src ../skill ];
  };
  cargoLock.lockFile = ../Cargo.lock;

  nativeBuildInputs = [ installShellFiles makeWrapper ];
  # `mx` is the everyday name; `manax` works too. Completions cover both.
  postInstall = ''
    # unsquashfs reads AppImages, curl talks to Flathub and GitHub (yours win if on PATH)
    wrapProgram $out/bin/manax --suffix PATH : ${lib.makeBinPath [ squashfsTools curl ]}
    ln -s manax $out/bin/mx
    installShellCompletion --cmd manax \
      --bash <($out/bin/manax completions bash) \
      --fish <($out/bin/manax completions fish) \
      --zsh  <($out/bin/manax completions zsh)
    # bash and fish load completions by command name; the files cover both names
    ln -s manax.bash $out/share/bash-completion/completions/mx.bash
    ln -s manax.fish $out/share/fish/vendor_completions.d/mx.fish
    # the agent skill (Agent Skills format), with a command reference made from --help
    mkdir -p $out/share/manax/skills
    cp -r skill/manax $out/share/manax/skills/manax
    $out/bin/manax __help-md > $out/share/manax/skills/manax/references/commands.md
    # nushell loads files from <data dir>/nushell/vendor/autoload on startup
    $out/bin/manax completions nushell > manax.nu
    install -Dm444 manax.nu $out/share/nushell/vendor/autoload/manax.nu
  '';

  meta = {
    description = "Manage NixOS apps by profile: edits your nixos-config and rebuilds";
    homepage = "https://github.com/Grimlace/manax";
    license = lib.licenses.asl20;
    mainProgram = "manax";
  };
}
