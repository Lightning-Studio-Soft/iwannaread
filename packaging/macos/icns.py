# Writes an .icns from PNG files: `python3 -I icns.py OUT.icns 16=a.png 32=b.png ...`.
# Every entry is a PNG, which macOS reads for each of these types since 10.7
# (the icns format: a 4-byte type, a 4-byte big-endian length that counts the
# 8 header bytes, then the data). scripts/packaging/mac.sh `icon` runs it.
import struct
import sys

# pixel size -> the entries that use it (16@2x and 32 share a size, and so on)
TYPES = {16: ["icp4"], 32: ["icp5", "ic11"], 64: ["icp6", "ic12"], 128: ["ic07"],
         256: ["ic08", "ic13"], 512: ["ic09", "ic14"], 1024: ["ic10"]}

out, pairs = sys.argv[1], sys.argv[2:]
body = b""
for pair in pairs:
    size, path = pair.split("=", 1)
    with open(path, "rb") as f:
        png = f.read()
    if png[:8] != b"\x89PNG\r\n\x1a\n" or struct.unpack(">II", png[16:24]) != (int(size), int(size)):
        sys.exit(f"{path} is not a {size}x{size} PNG")
    for kind in TYPES[int(size)]:
        body += kind.encode() + struct.pack(">I", len(png) + 8) + png
with open(out, "wb") as f:
    f.write(b"icns" + struct.pack(">I", len(body) + 8) + body)
