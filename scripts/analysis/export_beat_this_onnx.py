"""Export a Beat This! checkpoint to ONNX and check it (developer tool).

    pip install torch torchaudio onnx onnxruntime onnxscript \
        "beat_this @ https://github.com/CPJKU/beat_this/archive/main.zip"
    python export_beat_this_onnx.py small0 test-libraries/bench/beat_this_small0.onnx [audio file]

The model takes a log-mel spectrogram chunk of shape (1, frames, 128) -
frames up to 1500 (30 s at 50 frames/s) - and returns the beat and downbeat
logits, each (1, frames). Splitting a track into chunks, the spectrogram
and peak picking stay outside the model (OpenCrate does them in Rust).

With an audio file, the exported model is run with ONNX Runtime on the
file's first chunk and compared with PyTorch.
"""

import sys

import numpy as np
import torch


class Wrapped(torch.nn.Module):
    """The model with plain tensor outputs (ONNX has no dicts)."""

    def __init__(self, model):
        super().__init__()
        self.model = model

    def forward(self, spect):
        out = self.model(spect)
        return out["beat"], out["downbeat"]


def main():
    checkpoint, out = sys.argv[1], sys.argv[2]
    audio = sys.argv[3] if len(sys.argv) > 3 else None
    from beat_this.inference import load_model

    model = Wrapped(load_model(checkpoint, "cpu")).eval()
    example = torch.randn(1, 1500, 128)
    torch.onnx.export(
        model,
        (example,),
        out,
        input_names=["spect"],
        output_names=["beat", "downbeat"],
        dynamic_axes={"spect": {1: "frames"}, "beat": {1: "frames"}, "downbeat": {1: "frames"}},
        opset_version=17,
        dynamo=False,
    )
    import os

    print(f"{checkpoint} → {out} ({os.path.getsize(out) / 1e6:.1f} MB)")

    if audio:
        import essentia.standard as es
        import onnxruntime as ort
        from beat_this.preprocessing import LogMelSpect

        signal = es.MonoLoader(filename=audio, sampleRate=22050)()
        spect = LogMelSpect()(torch.tensor(signal, dtype=torch.float32))[:1500].unsqueeze(0)
        with torch.inference_mode():
            want_beat, want_down = (t.numpy() for t in model(spect))
        session = ort.InferenceSession(out)
        got_beat, got_down = session.run(None, {"spect": spect.numpy()})
        diff = max(np.abs(got_beat - want_beat).max(), np.abs(got_down - want_down).max())
        print(f"ONNX Runtime vs PyTorch on {spect.shape[1]} frames: max logit difference {diff:.2e}")


if __name__ == "__main__":
    main()
