#!/usr/bin/env python3
"""Generate Windows multi-resolution .ico and 256px .png from the Linux SVG icon.

Uses `ksvgtopng5` (with `QT_QPA_PLATFORM=offscreen`) to rasterize each target
resolution directly from `packaging/linux/dev.slintrust.ui-showcase.svg`, then
packs all 7 resolutions (16, 24, 32, 48, 64, 128, 256) into a single `.ico`.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image

ICON_SIZES = (16, 24, 32, 48, 64, 128, 256)


def main() -> int:
    script_dir = Path(__file__).resolve().parent
    repo_root = script_dir.parent.parent
    svg_path = (repo_root / "packaging" / "linux" / "dev.slintrust.ui-showcase.svg").resolve()
    out_png = script_dir / "dev.slintrust.ui-showcase.png"
    out_ico = script_dir / "dev.slintrust.ui-showcase.ico"

    if not svg_path.is_file():
        print(f"Error: SVG source not found: {svg_path}", file=sys.stderr)
        return 1

    ksvgtopng = shutil.which("ksvgtopng5")
    if ksvgtopng is None:
        print("Error: ksvgtopng5 is not installed in PATH.", file=sys.stderr)
        return 1

    env = os.environ.copy()
    env["QT_QPA_PLATFORM"] = "offscreen"

    rendered: dict[int, Image.Image] = {}
    with tempfile.TemporaryDirectory(prefix="slintrust-icon-") as tmp_dir_str:
        tmp_dir = Path(tmp_dir_str)
        for size in ICON_SIZES:
            tmp_png = tmp_dir / f"icon-{size}.png"
            subprocess.run(
                [ksvgtopng, str(size), str(size), str(svg_path), str(tmp_png)],
                env=env,
                check=True,
            )
            if size == 256:
                shutil.copyfile(tmp_png, out_png)
            with Image.open(tmp_png) as img:
                rendered[size] = img.convert("RGBA")

        base_img = rendered[256]
        extra_imgs = [rendered[s] for s in ICON_SIZES if s != 256]
        target_sizes = [(s, s) for s in ICON_SIZES]

        base_img.save(
            out_ico,
            format="ICO",
            sizes=target_sizes,
            append_images=extra_imgs,
        )

    # Verify all 7 resolutions are stored inside the generated .ico
    with Image.open(out_ico) as ico:
        actual_sizes = sorted(ico.info.get("sizes", set()))
        expected_sizes = sorted((s, s) for s in ICON_SIZES)
        if actual_sizes != expected_sizes:
            print(
                f"Error: ICO sizes mismatch. expected={expected_sizes}, actual={actual_sizes}",
                file=sys.stderr,
            )
            return 1

    print(f"Generated PNG: {out_png.relative_to(repo_root)} ({out_png.stat().st_size} bytes)")
    print(
        f"Generated ICO: {out_ico.relative_to(repo_root)} "
        f"({out_ico.stat().st_size} bytes, sizes={actual_sizes})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
