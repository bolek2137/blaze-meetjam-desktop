#!/usr/bin/env python3
"""Generate Windows/Tauri icons from the Blaze fire-glaze favicon.

Requires ``rsvg-convert`` (librsvg) on PATH. The SVG is the source of truth so
the web favicon, application tiles, and desktop executable cannot drift apart.
"""

import shutil
import struct
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT.parent / "blaze-server" / "static" / "favicon.svg"
OUT = ROOT / "src-tauri" / "icons"
ICO_SIZES = (16, 24, 32, 48, 64, 128, 256)


def render_png(size: int) -> bytes:
    if shutil.which("rsvg-convert") is None:
        raise SystemExit("rsvg-convert is required to render icon assets")
    result = subprocess.run(
        [
            "rsvg-convert",
            "--width",
            str(size),
            "--height",
            str(size),
            "--format",
            "png",
            str(SOURCE),
        ],
        check=True,
        capture_output=True,
    )
    return result.stdout


def encode_ico(images: list[tuple[int, bytes]]) -> bytes:
    """Pack PNG-compressed images into a Windows icon container."""
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = []
    payload = []
    for size, png in images:
        dimension = 0 if size >= 256 else size
        entries.append(
            struct.pack(
                "<BBBBHHII",
                dimension,
                dimension,
                0,
                0,
                1,
                32,
                len(png),
                offset,
            )
        )
        payload.append(png)
        offset += len(png)
    return header + b"".join(entries) + b"".join(payload)


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    png_by_size = {size: render_png(size) for size in set(ICO_SIZES) | {512}}
    for name, size in (
        ("32x32.png", 32),
        ("128x128.png", 128),
        ("128x128@2x.png", 256),
        ("icon.png", 512),
    ):
        (OUT / name).write_bytes(png_by_size[size])
    (OUT / "icon.ico").write_bytes(
        encode_ico([(size, png_by_size[size]) for size in ICO_SIZES])
    )
    print(f"Wrote fire-glaze icons to {OUT}")


if __name__ == "__main__":
    main()