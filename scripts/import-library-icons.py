#!/usr/bin/env python3
# Zaparoo Frontend
# Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
# SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
"""Fetch the built-in Hub tile icons from Lucide.

Reads the icon names from rust/zaparoo-app/src/data/icon_library.txt,
downloads the pinned lucide-static release from the npm registry into a new
temporary directory, and writes each icon to
resources/images/library/<name>.svg in the house style of the other Lucide
glyphs under resources/images/icons/: white strokes, 1.5 stroke width, the
24 unit viewBox, and Lucide's own class kept for attribution. The frontend
embeds exactly the files the manifest names (rust/frontend/build.rs).

Run after editing the manifest:

  just library-icons           fetch and write every icon, drop stale files
  just library-icons --check   fail if the folder and the manifest differ
"""

from __future__ import annotations

import argparse
import hashlib
import re
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

VERSION = "1.91.0"
TARBALL = f"https://registry.npmjs.org/lucide-static/-/lucide-static-{VERSION}.tgz"
# The registry's published integrity for this tarball (`dist.integrity`), as
# hex: a changed artifact fails loudly.
TARBALL_SHA512 = (
    "c80ab187c1f96625f326e9f2b0bcbe0e50abcdb9666ed64477f07674686013ff"
    "cb28aa6fd433bb166c8e772a620d8a0d42396a6a8d5f63bf35b45cd9b22048ce"
)

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "rust/zaparoo-app/src/data/icon_library.txt"
OUT = ROOT / "resources/images/library"

CHILD = re.compile(r"<(path|circle|rect|line|polyline|polygon|ellipse)\b([^>]*?)/>", re.S)
ROOT_CLASS = re.compile(r'<svg\b[^>]*\bclass="([^"]*)"', re.S)


def manifest_names() -> list[str]:
    names = []
    for raw in MANIFEST.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#") or line.startswith("["):
            continue
        names.append(line)
    if len(names) != len(set(names)):
        sys.exit("icon_library.txt lists a name twice")
    for name in names:
        if not re.fullmatch(r"[a-z0-9-]+", name):
            sys.exit(f"not a Lucide icon name: {name!r}")
    return names


def normalize(name: str, source: str) -> str:
    """Lucide's markup as the house style: one white stroke per element."""
    match = ROOT_CLASS.search(source)
    lucide_class = match.group(1) if match else f"lucide lucide-{name}"
    children = []
    for tag, attrs in CHILD.findall(source):
        attrs = re.sub(r'\s+stroke="[^"]*"', "", attrs)
        attrs = attrs.replace("currentColor", "#fff")
        attrs = " ".join(attrs.split())
        children.append(f' <{tag} {attrs} stroke="#fff"/>' if attrs else f' <{tag} stroke="#fff"/>')
    if not children:
        sys.exit(f"{name}: no drawable elements found")
    body = re.sub(r"<!--.*?-->", "", source, flags=re.S)
    inner = re.sub(r"^.*?<svg\b[^>]*>|</svg>\s*$", "", body.strip(), flags=re.S)
    leftover = CHILD.sub("", inner).strip()
    if leftover:
        sys.exit(f"{name}: unexpected markup {leftover[:60]!r}")
    return (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        f'<svg class="{lucide_class}" width="72" height="72" fill="none" '
        'stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" '
        'version="1.1" viewBox="0 0 24 24" xmlns="http://www.w3.org/2000/svg">\n'
        + "\n".join(children)
        + "\n</svg>\n"
    )


def fetch(names: list[str]) -> dict[str, str]:
    with tempfile.TemporaryDirectory(prefix="lucide-static-") as scratch:
        tarball = Path(scratch) / "lucide-static.tgz"
        with urllib.request.urlopen(TARBALL, timeout=60) as response:
            tarball.write_bytes(response.read())
        digest = hashlib.sha512(tarball.read_bytes()).hexdigest()
        if digest != TARBALL_SHA512:
            sys.exit(f"lucide-static {VERSION} changed: sha512 {digest}")
        wanted = {f"package/icons/{name}.svg": name for name in names}
        out: dict[str, str] = {}
        with tarfile.open(tarball, "r:gz") as archive:
            for member in archive.getmembers():
                name = wanted.get(member.name)
                if name is None or not member.isfile():
                    continue
                handle = archive.extractfile(member)
                if handle is None:
                    continue
                out[name] = handle.read().decode("utf-8")
        missing = sorted(set(names) - set(out))
        if missing:
            sys.exit(f"not in lucide-static {VERSION}: {', '.join(missing)}")
        return out


def check(names: list[str]) -> int:
    have = {path.stem for path in OUT.glob("*.svg")}
    want = set(names)
    if have == want:
        return 0
    for name in sorted(want - have):
        print(f"missing: resources/images/library/{name}.svg", file=sys.stderr)
    for name in sorted(have - want):
        print(f"not in the manifest: resources/images/library/{name}.svg", file=sys.stderr)
    print("run `just library-icons`", file=sys.stderr)
    return 1


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="compare the folder with the manifest")
    args = parser.parse_args()
    names = manifest_names()
    if args.check:
        return check(names)
    sources = fetch(names)
    OUT.mkdir(parents=True, exist_ok=True)
    for name in names:
        (OUT / f"{name}.svg").write_text(normalize(name, sources[name]), encoding="utf-8")
    for stale in OUT.glob("*.svg"):
        if stale.stem not in sources:
            stale.unlink()
    print(f"wrote {len(names)} icons from lucide-static {VERSION} to {OUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
