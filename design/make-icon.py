"""Packs the logo, as drawn by `cargo run --release --example shots -- <folder>`, into icon.ico.

    python make-icon.py <that folder> ../app/crates/app/icon.ico
"""
import struct, sys, zlib
from pathlib import Path

folder, out = Path(sys.argv[1]), Path(sys.argv[2])
parts = []
for n in (16, 20, 24, 32, 40, 48, 64, 256):
    px = bytearray((folder / f"logo-{n}.bgra").read_bytes())
    for i in range(0, len(px), 4):  # icons want plain colours, not ones multiplied by their transparency
        a = px[i + 3]
        if a:
            for k in range(3):
                px[i + k] = min(255, px[i + k] * 255 // a)
    rows = [px[y * n * 4:(y + 1) * n * 4] for y in range(n)]
    if n < 256:
        mask = bytes(((n + 31) // 32 * 4) * n)
        body = struct.pack("<IiiHHIIiiII", 40, n, n * 2, 1, 32, 0, n * n * 4 + len(mask), 0, 0, 0, 0) + b"".join(reversed(rows)) + mask
    else:
        def chunk(kind, data):
            return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
        rgba = b"".join(b"\0" + bytes(v for i in range(0, len(r), 4) for v in (r[i + 2], r[i + 1], r[i], r[i + 3])) for r in rows)
        body = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rgba, 9)) + chunk(b"IEND", b"")
    parts.append((n, body))
head, at = struct.pack("<HHH", 0, 1, len(parts)), 6 + 16 * len(parts)
for n, body in parts:
    head += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(body), at)
    at += len(body)
out.write_bytes(head + b"".join(b for _, b in parts))
print(out, at, "bytes")
