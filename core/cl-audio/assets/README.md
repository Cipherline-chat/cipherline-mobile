# Model weights

`silero_vad_16k.bin`: the weights of the Silero VAD speech detector (v6, 16 kHz branch), as raw little-endian f32 in
the order `src/vad.rs` reads them. 1.2 MB. SHA-256 `ffa2ebcab0227dd3d8e027d0cb7505a661f58f7e062563cf05959a650db34c72`.

- Source: https://github.com/snakers4/silero-vad (MIT licence, Copyright (c) 2020-present Silero Team). The numbers
  were taken from the `silero_vad_v6.onnx` file shipped inside the `faster-whisper` Python package (MIT).
- The network is run by our own code (`src/vad.rs`), checked against onnxruntime in that file's tests.

## FastEnhancer (speech enhancement, 16 kHz)

`fastenhancer_b_dns16.bin` (394,576 bytes) and `fastenhancer_s_dns16.bin` (813,328 bytes): the streaming FastEnhancer-B
(95,864 parameters) and FastEnhancer-S (200,388 parameters) networks trained on the DNS Challenge data, lowered to the
flat op list that `src/nnlite.rs` interprets (format documented at the top of `tools/onnx_to_blob.py`). The DFT
matrices are not stored; `nnlite` builds them from the transform length.

- Source: https://github.com/aask1357/fastenhancer (MIT licence, Copyright (c) 2025 AHN Sung Hwan). The numbers come
  from the authors' streaming ONNX exports (opset 18, `wav_in[1,256]` plus five caches):
  `fastenhancer_b.onnx` SHA-256 `e2d8758a91a5c7d59334fdd4b871900cbd311d6694d99d9e0a77662063e60434` (413 KB) and
  `fastenhancer_s.onnx` SHA-256 `d7c937d6b475dbe89a6e6a69853b685fe62d629f4c96077559c556ac6f8aaa2d` (833 KB).
- Regenerate (needs `onnx`, `numpy`, `onnxruntime`; `--check` also replays 40 hops through onnxruntime):
  `python3 -I tools/onnx_to_blob.py fastenhancer_b.onnx assets/fastenhancer_b_dns16.bin --check`, likewise for `s`.
- Checked in `src/fastenh.rs` against onnxruntime output stored in `tests/fixtures/fastenhancer_{b,s}_ref.txt`.
