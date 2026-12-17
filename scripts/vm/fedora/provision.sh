#!/usr/bin/env bash
# Runs as root inside the Fedora VM (scripts/vm/fedora/run.sh provision):
# the Fedora KDE Plasma edition's packages on top of Fedora Cloud, logged in
# at boot, plus test-only pieces (marked below). Firewall, SELinux and the
# Flatpak remotes stay as Fedora sets them: they are part of what is tested.
set -euxo pipefail
exec > >(tee -a /root/provision.log) 2>&1

dnf -y upgrade --refresh
# The edition's package set: the comps environment its installer uses, and
# what Fedora's KDE image adds (fedora-kiwi-descriptions teams/kde.xml): the
# KDE release package (presets, VARIANT_ID=kde, fedora-third-party, the
# Flathub remote definition) and Fedora's Plasma welcome.
dnf -y install @kde-desktop-environment
dnf -y swap --allowerasing fedora-release-cloud fedora-release-kde
dnf -y install --setopt=install_weak_deps=True fedora-release-kde plasma-welcome-fedora
# firewalld picks its zone from VARIANT_ID when first installed; here it was
# installed as "cloud" (public). Redo it as a KDE install does: the
# FedoraWorkstation zone, which leaves ports 1025-65535 open.
rm -f /etc/firewalld/firewalld.conf /usr/share/polkit-1/actions/org.fedoraproject.FirewallD1.policy \
  /usr/share/polkit-1/rules.d/org.fedoraproject.FirewallD1.rules
dnf -y reinstall firewalld
newest=$(rpm -q kernel-core --qf '%{VERSION}-%{RELEASE}.%{ARCH}\n' | sort -V | tail -n1)
# A desktop install has the full kernel modules (the cloud image has core only).
dnf -y install "kernel-modules-$newest" "kernel-modules-extra-$newest" flatpak

# ---- test-only from here
dnf -y install jq v4l-utils wayland-utils qt6-qttools spectacle
# The fake capture card (v4l2loopback, from RPM Fusion), as in the NixOS KDE VM.
dnf -y install "https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-$(rpm -E %fedora).noarch.rpm"
dnf -y install akmod-v4l2loopback "kernel-devel-$newest"
# Build the module for every kernel that is installed (an upgrade at the top may
# have brought a newer one than the cloud image's, and the reboot at the end
# boots the newest; akmods.service would only build it at that boot, racing
# systemd-modules-load, which loads v4l2loopback from the file below).
for k in $(rpm -q kernel-core --qf '%{VERSION}-%{RELEASE}.%{ARCH}\n' | sort -V); do
  [ "$k" = "$newest" ] || dnf -y install "kernel-devel-$k" || continue
  akmods --force --kernels "$k"
  depmod -a "$k"
done
# Fail now rather than at the first test: the module must exist for the kernel that boots.
modinfo -k "$newest" v4l2loopback >/dev/null
echo 'options v4l2loopback devices=1 video_nr=20 card_label="iwr HDMI sim" exclusive_caps=1 max_buffers=4' \
  >/etc/modprobe.d/v4l2loopback.conf
printf 'v4l2loopback\n9pnet_virtio\n' >/etc/modules-load.d/iwr-test.conf
# The host's /nix/store and the repository, read-only, for the test tools.
mkdir -p /nix/store /repo
grep -q '^nixstore ' /etc/fstab || cat >>/etc/fstab <<'EOF'
nixstore /nix/store 9p trans=virtio,version=9p2000.L,ro,msize=1048576,cache=loose,context=system_u:object_r:usr_t:s0,nofail 0 0
repo /repo 9p trans=virtio,version=9p2000.L,ro,msize=1048576,context=system_u:object_r:usr_t:s0,nofail 0 0
EOF

# The login screen, as on a real install: Fedora 44 KDE has Plasma Login
# Manager (SDDM before). No autologin: logging in with the password is what
# unlocks KWallet, which keeps the API key. The test types the password with
# `run.sh login`. Never locking or sleeping.
if [ -e /usr/lib/systemd/system/plasmalogin.service ]; then
  systemctl enable plasmalogin
elif [ -e /usr/lib/systemd/system/sddm.service ]; then
  systemctl enable sddm
else
  echo "no login manager installed" >&2
  exit 1
fi
# KDE's first-boot wizard (plasma-setup) runs until this file exists; a
# real install has long finished it, and the user exists already.
touch /etc/plasma-setup-done
printf '[Daemon]\nAutolock=false\nLockOnResume=false\nTimeout=0\n' >/etc/xdg/kscreenlockerrc
printf '[AC][SuspendAndShutdown]\nAutoSuspendAction=0\n[AC][Display]\nDimDisplayWhenIdle=false\nTurnOffDisplayWhenIdle=false\n' >/etc/xdg/powerdevilrc
systemctl set-default graphical.target

# What the tests should know about this install.
{
  echo "fedora: $(cat /etc/fedora-release)"
  echo "kernel: $newest"
  echo "plasma: $(rpm -q plasma-workspace)"
  echo "login manager: $(rpm -q plasma-login-manager sddm 2>/dev/null | grep -v "not installed")"
  echo "kwin: $(rpm -q kwin)"
  echo "flatpak: $(rpm -q flatpak)"
  echo "xdg-desktop-portal-kde: $(rpm -q xdg-desktop-portal-kde)"
  echo "selinux: $(getenforce)"
  echo "firewalld default zone: $(firewall-offline-cmd --get-default-zone 2>/dev/null || echo none)"
  echo "os variant: $(. /etc/os-release; echo "$VARIANT_ID")"
  echo "flatpak remotes:"; flatpak remotes --system --show-disabled --columns=name,options,url || true
} | tee /root/provision-facts.txt
systemctl reboot
