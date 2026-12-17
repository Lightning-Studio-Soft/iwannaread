/* LD_PRELOAD shim for the isolated GNOME session (scripts/gnome/session.sh).
 *
 * 1. Pin Mutter's XWayland to the display number in IWR_XWAYLAND_DISPLAY.
 *    Mutter always searches for a free X display from :0 upwards (giving up
 *    after 50 tries), and has no command-line option to choose one. libmutter
 *    exports meta_xwayland_override_display_number(), which Mutter's own test
 *    harness uses for exactly this; we call it before main() runs.
 *
 * 2. With IWR_SD_NOT_MANAGED=1, make sd_pid_get_user_unit() report -ENODATA,
 *    i.e. "this session is not systemd-managed". GNOME Shell then skips starting
 *    gnome-session-x11-services-ready.target (session.sh starts gsd-xsettings
 *    itself). Without it, GNOME 48/49 (libsystemd 257/258) fail with
 *    "Error fetching own systemd unit: No such file or directory" inside the
 *    agent sandbox's transient scope, and Mutter then never initialises its X11
 *    display: XWayland runs, but no X11 window is managed or shown. GNOME 50
 *    already takes the "not managed" path there. It also keeps the shell from
 *    ever talking to the user's real systemd manager.
 *
 * The libmutter symbol is looked up at run time, so in processes without
 * libmutter (the nix wrapper, XWayland, helpers) part 1 does nothing. Once
 * applied, the shim removes itself from LD_PRELOAD so children do not inherit it.
 *
 * Build: cc -shared -fPIC -O2 -o xwayland-display.so xwayland-display.c
 * (no -ldl, so the shim loads into GNOME builds linked against an older glibc)
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/types.h>

int sd_pid_get_user_unit(pid_t pid, char **unit)
{
  if (getenv("IWR_SD_NOT_MANAGED"))
    return -ENODATA;
  int (*real)(pid_t, char **) = (int (*)(pid_t, char **))dlsym(RTLD_NEXT, "sd_pid_get_user_unit");
  return real ? real(pid, unit) : -ENODATA;
}

__attribute__((constructor)) static void iwr_pin_xwayland_display(void)
{
  const char *num = getenv("IWR_XWAYLAND_DISPLAY");
  if (!num)
    return;
  void (*override)(int) = (void (*)(int))dlsym(RTLD_DEFAULT, "meta_xwayland_override_display_number");
  if (!override)
    return;
  override(atoi(num));
  fprintf(stderr, "iwr: meta_xwayland_override_display_number(%d)%s\n", atoi(num),
          getenv("IWR_SD_NOT_MANAGED") ? ", sd_pid_get_user_unit() -> -ENODATA" : "");
  unsetenv("LD_PRELOAD");
}
