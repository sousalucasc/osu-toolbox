"""Writes the licenses of everything inside the app to a text file.

Usage: python scripts/licenses.py THIRD-PARTY-LICENSES.txt
"""

import json
import re
import subprocess
import sys
from pathlib import Path

NAMES = re.compile(r"(licen[sc]e|copying|copyright|notice|unlicense)", re.IGNORECASE)
TARGETS = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"]


def cargo(*args):
    return subprocess.run(
        ["cargo", *args], check=True, stdout=subprocess.PIPE, encoding="utf-8"
    ).stdout


# Leaves out what is only used to build or test. Both releases are listed, so a
# package only one of them uses is still included.
used = set()
for target in TARGETS:
    tree = cargo(
        "tree", "--workspace", "--locked", "--target", target, "-e", "normal",
        "--prefix", "none", "-f", "{p}",
    )
    used |= {tuple(line.split()[:2]) for line in tree.splitlines() if line}
packages = json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"]

# The same text is written once, with everyone that uses it.
texts = {}
for package in packages:
    if package["source"] is None or (package["name"], "v" + package["version"]) not in used:
        continue
    title = f"{package['name']} {package['version']} ({package['license']})"
    folder = Path(package["manifest_path"]).parent
    # C libraries keep theirs a few folders down.
    files = [f for f in sorted(folder.rglob("*")) if f.is_file() and NAMES.match(f.stem)]
    files = [f for f in files if f.suffix.lower() in ("", ".md", ".txt") or "-" in f.name]
    found = {f.read_text(encoding="utf-8", errors="replace").strip() for f in files}
    for text in found or {f"No license file. See {package['repository']}"}:
        texts.setdefault(text, []).append(title)

# Code ported by hand rather than used as a package.
LAZER_FILES = [
    "src/osu/beatmap/{curve,mod,parse,path,slider_events,stacking,timing}.rs",
    "src/preview/map.rs, src/preview/map/health.rs",
    "src/preview/play.rs, src/preview/play/score.rs, src/preview/hitsounds.rs",
    "src/preview/raster/body.rs, src/preview/raster/gpu/pipelines.rs",
    "src/preview/assets/{hud,spinner}.rs",
    "src/preview/scene/{mod,hud,judgements,objects,screens,slider,spinner,stage}.rs",
]
MIT_PPY = """MIT License

Copyright (c) ppy Pty Ltd <contact@ppy.sh>.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""

line = "=" * 80
parts = ["osu-toolbox includes the software below."]
parts.append("\n".join([
    line,
    "osu!lazer and osu-framework (https://github.com/ppy/osu, MIT), ported in:",
    *LAZER_FILES,
    line,
    "",
    MIT_PPY,
]))
for text, titles in sorted(texts.items(), key=lambda item: item[1]):
    parts.append("\n".join([line, *sorted(set(titles)), line, "", text]))
Path(sys.argv[1]).write_text("\n\n".join(parts) + "\n", encoding="utf-8")
print(f"{len(texts)} licenses")
