# Can this user open the power PMU (RAPL energy-pkg) with perf_event_open(2)?
# nix shell nixpkgs#python3 -c python3 -I scripts/power/perf-access.py
import ctypes, os, struct, sys
libc = ctypes.CDLL(None, use_errno=True)
cfg = int(open('/sys/bus/event_source/devices/power/events/energy-pkg').read().strip().split('=')[1], 16)
typ = int(open('/sys/bus/event_source/devices/power/type').read())
attr = bytearray(128)
struct.pack_into('IIQ', attr, 0, typ, 128, cfg)
buf = (ctypes.c_char * 128).from_buffer(attr)
for pid, cpu in ((-1, 0), (os.getpid(), -1)):
    fd = libc.syscall(298, buf, pid, cpu, -1, 0)
    e = ctypes.get_errno()
    print(f"perf_event_open(type={typ}, config={cfg:#x}, pid={pid}, cpu={cpu}) -> {fd}", "" if fd >= 0 else os.strerror(e))
