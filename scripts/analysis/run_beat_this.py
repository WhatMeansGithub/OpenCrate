"""Run Beat This! (CPJKU, MIT) on the benchmark's reference tracks
(developer tool).

    pip install torch torchaudio essentia "beat_this @ https://github.com/CPJKU/beat_this/archive/main.zip"
    python run_beat_this.py test-libraries/bench/rekordbox.jsonl test-libraries/bench/beat_this [cpu|mps] [final0|small0]

Writes `<out>-beats.jsonl` (raw results) for `analysis_bench score`; turn
it into a DJ grid with fit_grid.py.

Audio is decoded with Essentia's loader, as in run_essentia.py, so both
hear the same samples. Its model is fetched from JKU on first use. No key
detection. Tracks already in the output are skipped, so an interrupted run
can continue.
"""

import json
import os
import sys

import numpy as np


def main():
    reference, out = sys.argv[1], sys.argv[2]
    device = sys.argv[3] if len(sys.argv) > 3 else "cpu"
    checkpoint = sys.argv[4] if len(sys.argv) > 4 else "final0"
    import essentia
    import essentia.standard as es
    from beat_this.inference import Audio2Beats

    essentia.log.warningActive = False
    tracker = Audio2Beats(checkpoint_path=checkpoint, device=device, dbn=False)
    locations = [json.loads(line)["location"] for line in open(reference) if line.strip()]
    paths = {"beats": f"{out}-beats.jsonl"}
    done = set()
    if os.path.exists(paths["beats"]):
        done = {json.loads(line)["location"] for line in open(paths["beats"]) if line.strip()}
    todo = [l for l in locations if l not in done and os.path.exists(l)]
    print(f"{len(todo)} tracks to analyse ({len(done)} done before)", flush=True)
    files = {kind: open(p, "a") for kind, p in paths.items()}
    for n, location in enumerate(todo, 1):
        try:
            audio = es.MonoLoader(filename=location, sampleRate=22050)()
            beats, downbeats = tracker(audio, 22050)
        except Exception as e:  # unreadable file: skip it
            print(f"  skipped {location}: {e}", flush=True)
            continue
        beats_ms = [float(b) * 1000.0 for b in beats]
        downbeats_ms = [float(d) * 1000.0 for d in downbeats]
        bpm = 60000.0 / float(np.median(np.diff(beats_ms))) if len(beats_ms) > 1 else None
        files["beats"].write(
            json.dumps({"location": location, "bpm": bpm, "beats": beats_ms, "downbeats": downbeats_ms}) + "\n"
        )
        for f in files.values():
            f.flush()
        if n % 25 == 0:
            print(f"  {n} / {len(todo)}", flush=True)


if __name__ == "__main__":
    main()
