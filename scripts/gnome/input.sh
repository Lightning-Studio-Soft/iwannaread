#!/usr/bin/env bash
# Real input for an isolated GNOME Shell started by session.sh, through Mutter's
# own virtual input devices (Clutter virtual pointer/keyboard, the same API the
# on-screen keyboard and Mutter's RemoteDesktop use). Events enter Mutter's seat
# like hardware events: Mutter picks the surface under the pointer, applies
# input regions and focus rules, and delivers to Wayland or XWayland clients.
#
#   scripts/gnome/input.sh <state-dir> init              # create the devices (session.sh does this)
#   scripts/gnome/input.sh <state-dir> move X Y          # absolute motion, stage (logical) coords
#   scripts/gnome/input.sh <state-dir> click X Y [BTN]   # move, press, release (BTN 1 = primary)
#   scripts/gnome/input.sh <state-dir> drag X0 Y0 X1 Y1 [STEPS]  # press, move in steps, release
#   scripts/gnome/input.sh <state-dir> key KEYNAME       # press and release, e.g. a, Return
#   scripts/gnome/input.sh <state-dir> combo K1+K2+KEY   # hold, tap, release, e.g. Control_L+Alt_L+y
#   scripts/gnome/input.sh <state-dir> scroll X Y N      # move, then N wheel clicks down (N < 0: up)
#   scripts/gnome/input.sh <state-dir> type TEXT         # type [A-Za-z0-9/-] as key presses
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
state=${1:?state dir}; cmd=${2:?command}
init='const Clutter = imports.gi.Clutter;
  const seat = global.stage.context.get_backend().get_default_seat();
  globalThis.__iwrPtr ??= seat.create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);
  globalThis.__iwrKbd ??= seat.create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
  const now = () => imports.gi.GLib.get_monotonic_time();'
# Absolute motion is asynchronous, and the very first one on a new device lands
# at x=0, so resend until the pointer is really there; returns the position.
goto='const sleep = ms => new Promise(r => imports.gi.GLib.timeout_add(0, ms, () => { r(); return false; }));
  const goto = async (x, y) => {
    for (let i = 0; i < 20; i++) {
      __iwrPtr.notify_absolute_motion(now(), x, y);
      await sleep(30);
      const [px, py] = global.get_pointer();
      if (px === x && py === y) return [px, py];
    }
    throw new Error(`pointer did not reach ${x},${y}`);
  };'
case "$cmd" in
init)
  "$here/eval.sh" "$state" "(() => { $init return true; })()" ;;
move)
  x=${3:?x}; y=${4:?y}
  "$here/eval.sh" "$state" "(async () => { $init $goto return await goto($x, $y); })()" ;;
click)
  x=${3:?x}; y=${4:?y}; b=${5:-1}
  "$here/eval.sh" "$state" "(async () => { $init $goto
    const at = await goto($x, $y);
    __iwrPtr.notify_button(now(), $b, Clutter.ButtonState.PRESSED);
    await sleep(50);
    __iwrPtr.notify_button(now(), $b, Clutter.ButtonState.RELEASED);
    await sleep(50);
    return at; })()" ;;
drag)
  # drag X0 Y0 X1 Y1 [STEPS]: press at X0,Y0, move in STEPS, release at X1,Y1.
  x0=${3:?x0}; y0=${4:?y0}; x1=${5:?x1}; y1=${6:?y1}; n=${7:-8}
  "$here/eval.sh" "$state" "(async () => { $init $goto
    await goto($x0, $y0);
    __iwrPtr.notify_button(now(), 1, Clutter.ButtonState.PRESSED);
    await sleep(80);
    for (let i = 1; i <= $n; i++) {
      __iwrPtr.notify_absolute_motion(now(), $x0 + ($x1 - $x0) * i / $n, $y0 + ($y1 - $y0) * i / $n);
      await sleep(40);
    }
    const at = await goto($x1, $y1);
    await sleep(80);
    __iwrPtr.notify_button(now(), 1, Clutter.ButtonState.RELEASED);
    await sleep(50);
    return at; })()" ;;
key)
  k=${3:?keyname}
  "$here/eval.sh" "$state" "(async () => { $init $goto
    __iwrKbd.notify_keyval(now(), Clutter.KEY_$k, Clutter.KeyState.PRESSED);
    await sleep(30);
    __iwrKbd.notify_keyval(now(), Clutter.KEY_$k, Clutter.KeyState.RELEASED);
    await sleep(30);
    return true; })()" ;;
combo)
  # combo Control_L+Alt_L+y: press each key in order, release in reverse.
  keys=${3:?keynames joined by +}
  case "$keys" in *[!A-Za-z0-9_+]*) echo "bad combo $keys" >&2; exit 2 ;; esac
  js=$(tr '+' '\n' <<<"$keys" | sed 's/.*/Clutter.KEY_&/' | paste -sd, -)
  "$here/eval.sh" "$state" "(async () => { $init $goto
    const keys = [$js];
    for (const k of keys) { __iwrKbd.notify_keyval(now(), k, Clutter.KeyState.PRESSED); await sleep(30); }
    for (const k of keys.reverse()) { __iwrKbd.notify_keyval(now(), k, Clutter.KeyState.RELEASED); await sleep(30); }
    return true; })()" ;;
scroll)
  x=${3:?x}; y=${4:?y}; n=${5:?clicks}
  case "$n" in -[0-9]*|[0-9]*) ;; *) echo "bad count $n" >&2; exit 2 ;; esac
  "$here/eval.sh" "$state" "(async () => { $init $goto
    const at = await goto($x, $y);
    const d = $n < 0 ? Clutter.ScrollDirection.UP : Clutter.ScrollDirection.DOWN;
    for (let i = 0; i < Math.abs($n); i++) {
      __iwrPtr.notify_discrete_scroll(now(), d, Clutter.ScrollSource.WHEEL);
      await sleep(40);
    }
    return at; })()" ;;
type)
  # One key press per character, by keyval name: letters, digits, - and /.
  text=${3:?text}
  case "$text" in *[!A-Za-z0-9/-]*) echo "type: only [A-Za-z0-9/-]" >&2; exit 2 ;; esac
  js=$(grep -o . <<<"$text" | sed 's|^-$|minus|; s|^/$|slash|; s/.*/Clutter.KEY_&/' | paste -sd, -)
  "$here/eval.sh" "$state" "(async () => { $init $goto
    for (const k of [$js]) {
      __iwrKbd.notify_keyval(now(), k, Clutter.KeyState.PRESSED); await sleep(30);
      __iwrKbd.notify_keyval(now(), k, Clutter.KeyState.RELEASED); await sleep(30);
    }
    return true; })()" ;;
*) echo "unknown command $cmd" >&2; exit 2 ;;
esac
