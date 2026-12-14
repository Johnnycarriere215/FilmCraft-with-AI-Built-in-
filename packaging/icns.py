#!/usr/bin/env python3
"""Pack PNG renders into a macOS .icns file.

iconutil only exists on macOS, so this writes the file itself and every machine can build the icon.

  packaging/icns.py out.icns 16=a.png 32=b.png ... 1024=z.png
"""

import struct
import sys

# .icns chunk type and the pixel size it holds.
SLOTS = [
    ("icp4", 16),
    ("icp5", 32),
    ("icp6", 64),
    ("ic07", 128),
    ("ic08", 256),
    ("ic09", 512),
    ("ic10", 1024),
    ("ic11", 32),
    ("ic12", 64),
    ("ic13", 256),
    ("ic14", 512),
]


def pack(files: dict[int, str]) -> bytes:
    """Return the bytes of an .icns file built from {pixel size: PNG path}."""
    chunks = []
    for kind, size in SLOTS:
        with open(files[size], "rb") as handle:
            data = handle.read()
        chunks.append(kind.encode("ascii") + struct.pack(">I", len(data) + 8) + data)
    body = b"".join(chunks)
    return b"icns" + struct.pack(">I", len(body) + 8) + body


def main(argv: list[str]) -> None:
    out = argv[1]
    files = {int(size): path for size, path in (pair.split("=", 1) for pair in argv[2:])}
    with open(out, "wb") as handle:
        handle.write(pack(files))


if __name__ == "__main__":
    main(sys.argv)
