"""Fit an analyser's raw beats to one straight DJ grid (developer tool).

    python fit_grid.py test-libraries/bench/beat_this-beats.jsonl test-libraries/bench/beat_this-grid.jsonl

Reads the benchmark's JSON lines (raw `beats`, optional `downbeats`) and
writes a constant-tempo grid per track, as a DJ app would store it:

- Tempo and phase by least squares on (beat number, time). Beats are
  numbered with the current fit, starting from the first 16 beats and
  refitting as the span doubles, so a slightly wrong beat length can't
  shift the numbering of later beats; beats more than a quarter beat off
  the line (breakdowns, fills) are left out of the next fit.
- The grid runs from the first to the last detected beat.
- Bar 1: of the four ways to group the beats into bars, the one that puts
  the most detected downbeats on a bar line (no downbeats: none written).

Needs only numpy.
"""

import json
import sys

import numpy as np


def fit(beats_ms):
    t = np.array(sorted(beats_ms))
    if len(t) < 8:
        return None
    step = float(np.median(np.diff(t)))
    offset = t[0]
    keep = np.ones(len(t), dtype=bool)
    span = 16
    while True:
        k = np.round((t - offset) / step)
        use = keep & (k < span)
        if use.sum() >= 4:
            step, offset = np.polyfit(k[use], t[use], 1)
        resid = t - (offset + np.round((t - offset) / step) * step)
        keep = np.abs(resid) < step / 4
        if span >= k[-1]:
            break
        span *= 2
    k = np.round((t - offset) / step)
    first, last = int(k[keep].min()), int(k[keep].max())
    return step, offset, first, last


def grid(entry):
    f = fit(entry.get("beats") or [])
    if f is None:
        return None
    step, offset, first, last = f
    beats = [offset + i * step for i in range(first, last + 1)]
    out = {"location": entry["location"], "bpm": 60000.0 / step, "beats": beats}
    if entry.get("key"):
        out["key"] = entry["key"]
    downbeats = entry.get("downbeats") or []
    if downbeats:
        votes = [0, 0, 0, 0]
        for d in downbeats:
            i = round((d - offset) / step)
            if first <= i <= last and abs(offset + i * step - d) < step / 4:
                votes[(i - first) % 4] += 1
        phase = int(np.argmax(votes))
        out["downbeats"] = beats[phase::4]
    return out


def main():
    src, dst = sys.argv[1], sys.argv[2]
    n = 0
    with open(dst, "w") as out:
        for line in open(src):
            if not line.strip():
                continue
            g = grid(json.loads(line))
            if g:
                out.write(json.dumps(g) + "\n")
                n += 1
    print(f"{n} grids → {dst}")


if __name__ == "__main__":
    main()
