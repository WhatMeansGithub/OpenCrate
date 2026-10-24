"""Run Essentia on the benchmark's reference tracks (developer tool).

    pip install essentia          # in a virtualenv
    python run_essentia.py test-libraries/bench/rekordbox.jsonl test-libraries/bench/essentia

Writes `<out>-beats.jsonl` (raw results) for `analysis_bench score`; turn
it into a DJ grid with fit_grid.py.

Essentia has no downbeat tracker, so there are no downbeats. Times are in
ms of Essentia's own decoding (MP3 decoders differ; the benchmark reports
the offset per file type). Runs one process per CPU core; tracks already
in the output are skipped, so an interrupted run can be continued.
"""

import json
import os
import sys
from multiprocessing import Pool



def analyse(location):
    import essentia
    import essentia.standard as es

    essentia.log.warningActive = False
    try:
        audio = es.MonoLoader(filename=location, sampleRate=44100)()
    except Exception as e:  # unreadable file: skip it
        return location, None, str(e)
    bpm, beats, _, _, _ = es.RhythmExtractor2013(method="multifeature")(audio)
    key, scale, _ = es.KeyExtractor(profileType="edma")(audio)
    beats_ms = [float(b) * 1000.0 for b in beats]
    name = key + ("m" if scale == "minor" else "")
    return location, {"bpm": float(bpm), "beats": beats_ms, "key": name}, None


def main():
    reference, out = sys.argv[1], sys.argv[2]
    locations = [json.loads(line)["location"] for line in open(reference) if line.strip()]
    paths = {"beats": f"{out}-beats.jsonl"}
    done = set()
    if os.path.exists(paths["beats"]):
        done = {json.loads(line)["location"] for line in open(paths["beats"]) if line.strip()}
    todo = [l for l in locations if l not in done and os.path.exists(l)]
    print(f"{len(todo)} tracks to analyse ({len(done)} done before)", flush=True)
    files = {kind: open(p, "a") for kind, p in paths.items()}
    with Pool(os.cpu_count()) as pool:
        for n, (location, result, error) in enumerate(pool.imap_unordered(analyse, todo), 1):
            if result is None:
                print(f"  skipped {location}: {error}", flush=True)
                continue
            files["beats"].write(json.dumps({"location": location, **result}) + "\n")
            for f in files.values():
                f.flush()
            if n % 25 == 0:
                print(f"  {n} / {len(todo)}", flush=True)


if __name__ == "__main__":
    main()
