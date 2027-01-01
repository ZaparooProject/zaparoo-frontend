#!/usr/bin/env bash
# Zaparoo Frontend
# Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
# SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
#
# Render the frontend's screens offline through the software renderer (the
# same pipeline the MiSTer build presents through) in the CRT modes, 540p,
# 720p and 1080p. Output lands in output/snapshots/<screen>-<w>x<h>.png. Pass a
# language (e.g. `de`) as the first argument to render through a bundled
# translation.
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd -- "$script_dir/.." && pwd -P)"
out="$repo_root/output/snapshots"
lang="${1:-}"

cd "$repo_root/rust"
cargo build -q -p frontend --features snapshot --bin snapshot
# Match cargo's command-scoped target directory instead of running a stale
# host binary when rendering from an isolated or container build.
snapshot="${CARGO_TARGET_DIR:-target}/debug/snapshot"
mkdir -p "$out"

# shellcheck source=scripts/snapshot-screens.sh
. "$script_dir/snapshot-screens.sh"

render() {
    local w="$1" h="$2" screen="$3"
    local file="$out/${screen}-${w}x${h}${lang:+-$lang}.png"
    if [ -n "$lang" ]; then
        ZAPAROO_SNAPSHOT_LANG="$lang" "$snapshot" "$w" "$h" "$file" "$screen" > /dev/null
    else
        "$snapshot" "$w" "$h" "$file" "$screen" > /dev/null
    fi
    echo "$file"
}

for size in "960 540" "1280 720" "1920 1080"; do
    # shellcheck disable=SC2086
    set -- $size
    for screen in "${digital_screens[@]}"; do
        render "$1" "$2" "$screen"
    done
done
# 4:3 and 16:9 at NTSC height, then 480i.
for size in "352 240" "468 240" "720 480"; do
    # shellcheck disable=SC2086
    set -- $size
    for screen in "${crt_screens[@]}"; do
        render "$1" "$2" "$screen"
    done
done
# The PAL CRT scene is 48 lines taller: the list card and its row window
# are the part of the layout that has to follow it.
for screen in crt-games-list crt-fast-scroll; do
    render 352 288 "$screen"
    render 468 288 "$screen"
done
