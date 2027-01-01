#!/usr/bin/env bash
# Zaparoo Frontend
# Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
# SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
#
# Fail when any CRT snapshot draws a label that starts off a whole pixel.
# Slint's software renderer places glyphs at quarter-pixel positions, which
# smears the 6x8 bitmap face, so every CRT label has to start on the pixel
# grid, at one of the face's two sizes (docs/style.md, "Integer-pixel
# drawing"). Renders each CRT fixture with the snapshot tool's text probe on:
# at NTSC and PAL height, in 4:3 and 16:9, at 480i, at NTSC with the help bar
# hidden, in Korean and Arabic (their fallback glyphs have fractional widths,
# which push the bitmap labels beside them off the grid), 336 px wide (where
# centered cards come out an odd width), and at the largest, smallest and an
# odd screen margin. Fallback text itself is antialiased and is not judged.
#
# The report names the label and what is wrong with it. Build with
# SLINT_EMIT_DEBUG_INFO=1 to have it name the .slint elements as well.
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd -- "$script_dir/.." && pwd -P)"

cd "$repo_root/rust"
cargo build -q -p frontend --features snapshot --bin snapshot
snapshot="${CARGO_TARGET_DIR:-target}/debug/snapshot"
frame_dir="$(mktemp -d)"
trap 'rm -rf -- "$frame_dir"' EXIT

# shellcheck source=scripts/snapshot-screens.sh
. "$script_dir/snapshot-screens.sh"

# Prints a line per off-grid label; fails when the fixture does not render.
probe() {
    local width="$1" height="$2" help_bar="$3" lang="$4" margins="${5/,/ }" screen="$6"
    local frame="$frame_dir/$screen-$width-$height-$help_bar-$lang-$5.png" output line
    if ! output="$(ZAPAROO_SNAPSHOT_TEXT_PROBE=1 ZAPAROO_SNAPSHOT_HELP_BAR="$help_bar" \
        ZAPAROO_SNAPSHOT_LANG="$lang" ZAPAROO_SNAPSHOT_MARGINS="$margins" "$snapshot" "$width" "$height" "$frame" "$screen" 2>&1)"; then
        printf '%s\n' "$output" >&2
        echo "$screen ${width}x$height help bar $help_bar $lang margins $5 did not render" >&2
        return 1
    fi
    rm -f -- "$frame"
    while IFS= read -r line; do
        if [[ "$line" == "off-grid text: "* ]]; then
            echo "$screen ${width}x$height help bar $help_bar $lang margins $5: ${line#off-grid text: }"
        fi
    done <<< "$output"
}
export -f probe
export snapshot frame_dir

jobs="$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)"
# xargs exits non-zero when any probe fails; what the other screens reported
# still prints.
failed=0
report="$(
    for pass in "352 240 on en 0,0" "352 288 on en 0,0" "352 240 off en 0,0" \
        "352 240 on ko 0,0" "352 240 on ar 0,0" "336 240 on en 0,0" \
        "468 240 on en 0,0" "468 288 on en 0,0" "720 480 on en 0,0" \
        "352 240 on en 24,12" "352 240 on en -6,-12" "352 240 on en 7,5"; do
        for screen in "${crt_screens[@]}"; do
            echo "$pass $screen"
        done
    done | xargs -P "$jobs" -L 1 bash -c 'probe "$@"' _
)" || failed=1

if [ -n "$report" ]; then
    sort <<< "$report"
    echo "$(($(wc -l <<< "$report"))) problem(s) with CRT labels: off the pixel grid, or not 8 or 16 px" >&2
    failed=1
fi
if [ "$failed" -ne 0 ]; then
    exit 1
fi
echo "CRT labels: all on the pixel grid, at 8 or 16 px"
