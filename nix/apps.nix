# The user profile: every installed app that doesn't need NixOS, in one buildEnv.
# `manax` builds it with `nix build --profile ~/.local/state/nix/profiles/manax`, so adding
# or removing such an app only evaluates this, without sudo or a system rebuild.
{ pkgs, catalog, host, inputs ? { }, customDir ? dirOf catalog + "/custom" }:
let
  inherit (pkgs) lib;
  r = import ./resolve.nix { inherit lib catalog host inputs customDir; };
  apps = map (r.pkgOf pkgs) r.userApps;
  state = pkgs.writeTextDir "share/manax/state.json" (builtins.toJSON (r.stateFor pkgs r.userApps));
in pkgs.buildEnv {
  name = "manax-apps";
  paths = apps ++ [ state ];
  ignoreCollisions = true;   # same as the system profile
  extraOutputsToInstall = [ "man" ];
}
