# Records an MJPEG V4L2 capture device (on the PC with the card; plain Python,
# no packages): every EVERY-th frame saved as a JPEG
# in OUTDIR, named by its index; times.tsv gives each saved frame's monotonic
# time. Usage: python3 -I this.py /dev/videoN OUTDIR SECONDS [EVERY]
import fcntl, mmap, os, select, struct, sys, time
dev, outdir, secs = sys.argv[1], sys.argv[2], float(sys.argv[3])
every = int(sys.argv[4]) if len(sys.argv) > 4 else 2
os.makedirs(outdir, exist_ok=True)
def IOC(d, nr, size): return (d << 30) | (size << 16) | (ord('V') << 8) | nr
S_FMT, REQBUFS, QUERYBUF, QBUF, DQBUF, STREAMON, STREAMOFF = IOC(3,5,208), IOC(3,8,20), IOC(3,9,88), IOC(3,15,88), IOC(3,17,88), IOC(1,18,4), IOC(1,19,4)
fd = os.open(dev, os.O_RDWR | os.O_NONBLOCK)
fmt = bytearray(208); struct.pack_into('I', fmt, 0, 1)
struct.pack_into('IIII', fmt, 8, 1920, 1080, struct.unpack('I', b'MJPG')[0], 1)
fcntl.ioctl(fd, S_FMT, fmt)
req = bytearray(struct.pack('III', 4, 1, 1) + bytes(8)); fcntl.ioctl(fd, REQBUFS, req)
maps = []
for i in range(struct.unpack_from('I', req, 0)[0]):
    b = bytearray(88); struct.pack_into('III', b, 0, i, 1, 0); struct.pack_into('I', b, 60, 1)
    fcntl.ioctl(fd, QUERYBUF, b)
    maps.append(mmap.mmap(fd, struct.unpack_from('I', b, 72)[0], mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE, offset=struct.unpack_from('I', b, 64)[0]))
    fcntl.ioctl(fd, QBUF, b)
fcntl.ioctl(fd, STREAMON, struct.pack('I', 1))
t0 = time.monotonic(); n = saved = 0; times = []
while time.monotonic() - t0 < secs:
    r, _, _ = select.select([fd], [], [], 2)
    if not r: continue
    b = bytearray(88); struct.pack_into('I', b, 4, 1); struct.pack_into('I', b, 60, 1)
    fcntl.ioctl(fd, DQBUF, b)
    idx, used = struct.unpack_from('I', b, 0)[0], struct.unpack_from('I', b, 8)[0]
    if n % every == 0:
        open(f'{outdir}/frame-{saved:05d}.jpg', 'wb').write(maps[idx][:used])
        times.append(f'{saved}\t{time.monotonic() - t0:.4f}'); saved += 1
    n += 1
    fcntl.ioctl(fd, QBUF, b)
fcntl.ioctl(fd, STREAMOFF, struct.pack('I', 1))
open(f'{outdir}/times.tsv', 'w').write('\n'.join(times) + '\n')
print(f'{n} frames in {time.monotonic() - t0:.1f} s, {saved} saved')
