#!/usr/bin/env bash
# Builds xwax's C timecoder from Mixxx and checks that opendj-timecode
# decodes every scene exactly as it does. With --golden, also rewrites
# tests/golden from the C output. See README.md.
set -euo pipefail

MIXXX_COMMIT=3eb7d1e32e804aff12ffb67824946289efe3ca87
FILES="timecoder.c timecoder.h timecoder_mk2.c timecoder_mk2.h lut.c lut.h
lut_mk2.c lut_mk2.h filters.c filters.h pitch.h pitch_kalman.c pitch_kalman.h
ringbuffer.c ringbuffer.h fmatrix.c fmatrix.h complex.h types.h debug.h"

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

echo "Fetching xwax from Mixxx $MIXXX_COMMIT"
for f in $FILES; do
    curl -sSfL -o "$work/$f" \
        "https://raw.githubusercontent.com/mixxxdj/mixxx/$MIXXX_COMMIT/lib/xwax/$f"
done
cp "$here/harness.c" "$work/"
(cd "$work" && cc -O2 -I. -o harness harness.c timecoder.c timecoder_mk2.c lut.c \
    lut_mk2.c filters.c pitch_kalman.c ringbuffer.c fmatrix.c -lm 2>/dev/null)
mkdir -p "$work/lut"

cargo build --release -q --manifest-path "$root/Cargo.toml" -p opendj-timecode --example oracle
oracle="$root/target/release/examples/oracle"

formats="serato_2a serato_2b serato_cd traktor_a traktor_b traktor_mk2_a traktor_mk2_b
traktor_mk2_cd mixvibes_v2 mixvibes_7inch pioneer_a pioneer_b algoriddim_a algoriddim_b"
scenes="play fast slow reverse scratch drop noise lift phono"

runs=0
fails=0
for f in $formats; do
    for s in $scenes; do
        "$oracle" signal "$f" "$s" > "$work/signal.raw"
        for opt in "0 0" "1 0" "0 1"; do
            # shellcheck disable=SC2086
            (cd "$work" && ./harness "$f" 48000 $opt lut < signal.raw 2>/dev/null) \
                | grep '^[0-9]' > "$work/c.txt" || true
            # shellcheck disable=SC2086
            "$oracle" decode "$f" 48000 $opt < "$work/signal.raw" > "$work/rust.txt"
            runs=$((runs + 1))
            if ! cmp -s "$work/c.txt" "$work/rust.txt"; then
                fails=$((fails + 1))
                echo "DIFFERS: $f $s (phono, alpha-beta = $opt)"
                diff "$work/c.txt" "$work/rust.txt" | head -4
            fi
        done
    done
done
echo "$runs runs, $fails differ"

if [ "${1:-}" = "--golden" ]; then
    golden="$here/../tests/golden"
    while read -r f s ph ab name; do
        "$oracle" signal "$f" "$s" > "$work/signal.raw"
        (cd "$work" && ./harness "$f" 48000 "$ph" "$ab" lut < signal.raw 2>/dev/null) \
            | grep '^[0-9]' | awk 'NR % 16 == 0' > "$golden/$name.txt"
    done < "$here/golden.list"
    echo "Rewrote $golden"
fi

[ "$fails" -eq 0 ]
