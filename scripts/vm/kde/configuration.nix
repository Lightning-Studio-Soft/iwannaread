# A throwaway NixOS VM with a full KDE Plasma 6 desktop, for the Phase 1 exit
# test on real Plasma (scripts/e2e/pipeline-live.sh kde). The user asked for
# it: no KDE Plasma machine is available.
#
#   nix build .#nixosConfigurations.kde-test-vm.config.system.build.vm
#   scripts/vm/kde/run.sh start|ssh|stop
#
# QEMU runs headless (no window on the host desktop) with a virtio GPU; SSH
# is forwarded to 127.0.0.1:2223 only, with a key generated into
# .cache/vm/kde/. The guest mounts the host's /nix/store (the build-vm
# default), so binaries built in the dev shell run unchanged, and the
# repository at /repo.
{ config, pkgs, ... }:
{
  system.stateVersion = "26.05";
  networking.hostName = "iwr-kde";

  users.users.tester = {
    isNormalUser = true;
    extraGroups = [ "video" "input" ];
    openssh.authorizedKeys.keyFiles = [ ./id.pub ];
  };
  services.openssh = {
    enable = true;
    settings.PasswordAuthentication = false;
  };

  # Plasma 6 on Wayland, logged in at boot, never locking.
  services.desktopManager.plasma6.enable = true;
  services.displayManager.sddm = {
    enable = true;
    wayland.enable = true;
  };
  services.displayManager.autoLogin = {
    enable = true;
    user = "tester";
  };
  services.displayManager.defaultSession = "plasma";
  environment.etc."xdg/kscreenlockerrc".text = ''
    [Daemon]
    Autolock=false
    LockOnResume=false
    Timeout=0
  '';
  environment.etc."xdg/powerdevilrc".text = ''
    [AC][SuspendAndShutdown]
    AutoSuspendAction=0
    [AC][Display]
    DimDisplayWhenIdle=false
    TurnOffDisplayWhenIdle=false
  '';
  # The test reads window geometry from a KWin script's console.log, which
  # KWin writes to the user journal under the kwin_scripting category.
  environment.sessionVariables.QT_LOGGING_RULES = "kwin_scripting.debug=true";
  systemd.user.settings.Manager.DefaultEnvironment = "QT_LOGGING_RULES=kwin_scripting.debug=true";
  # PipeWire for the ScreenCast portal (xdg-desktop-portal-kde comes with Plasma).
  services.pipewire = {
    enable = true;
    pulse.enable = false;
  };
  hardware.graphics.enable = true;

  # A fake HDMI capture card for the V4L2 capture source (docs/phase2/capture-card.md):
  # iwr-hdmi-sim writes 1080p frames into /dev/video20 as a V4L2 output, and
  # iwr-capture's V4l2Source reads them back as a capture device.
  # exclusive_caps=1 makes the node look like a real capture card to readers:
  # it reports VIDEO_OUTPUT only until a writer has set a format, then
  # VIDEO_CAPTURE only, so the simulator must start first. The host never
  # loads this module (the host's /dev/video0-1 are a real webcam).
  boot.extraModulePackages = [ config.boot.kernelPackages.v4l2loopback ];
  boot.kernelModules = [ "v4l2loopback" ];
  boot.extraModprobeConfig = ''
    options v4l2loopback devices=1 video_nr=20 card_label="iwr HDMI sim" exclusive_caps=1 max_buffers=4
  '';

  fonts.packages = [ pkgs.noto-fonts-cjk-sans ];
  environment.systemPackages = with pkgs; [
    jq
    imagemagick
    util-linux
    procps
    kdePackages.spectacle
    kdePackages.libkscreen
    kdePackages.qttools # qdbus
    wayland-utils
    v4l-utils # v4l2-ctl, to cross-check the loopback device from the guest
  ];

  virtualisation.vmVariant.virtualisation = {
    memorySize = 12288;
    cores = 8;
    diskSize = 8192;
    forwardPorts = [
      {
        from = "host";
        host.address = "127.0.0.1";
        host.port = 2223;
        guest.port = 22;
      }
    ];
    sharedDirectories.repo = {
      # The run script expands this when the VM starts (scripts/vm/kde/run.sh exports it).
      source = "$IWR_REPO";
      target = "/repo";
    };
  };
}
