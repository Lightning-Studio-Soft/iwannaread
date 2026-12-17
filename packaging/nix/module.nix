# NixOS module: `programs.iwannaread.enable = true;`
#
#   inputs.iwannaread.url = "…";
#   nixosConfigurations.<host> = nixpkgs.lib.nixosSystem {
#     modules = [ inputs.iwannaread.nixosModules.default { programs.iwannaread.enable = true; } ];
#   };
#
# The flake's `nixosModules.default` sets `package` to its own build.
{
  config,
  lib,
  ...
}:
let
  cfg = config.programs.iwannaread;
in
{
  options.programs.iwannaread = {
    enable = lib.mkEnableOption "iwannaread, a real-time screen translator for games";
    package = lib.mkOption {
      type = lib.types.package;
      description = "The iwannaread package.";
    };
    phoneView.openFirewall = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Open TCP port 47615 for the phone view (translations on phones and
        tablets on the LAN; off until turned on in Settings).
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    # The binary, its .desktop file (the GlobalShortcuts portal needs it) and icon.
    environment.systemPackages = [ cfg.package ];
    # Capture on KDE, GNOME and niri, and the global shortcuts, go through
    # the desktop portals, which the desktop's own module enables (Plasma,
    # GNOME, COSMIC). COSMIC, sway and Hyprland capture without one.
    networking.firewall.allowedTCPPorts = lib.mkIf cfg.phoneView.openFirewall [ 47615 ];
  };
}
