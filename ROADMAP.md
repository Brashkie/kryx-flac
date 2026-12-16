# Roadmap — kryx-flac

A fully-owned FLAC codec (zero third-party, pure Rust), grown by proven need.

## M1 — Decoder core ✅
Bit reader, STREAMINFO, frames, all subframes (CONSTANT/VERBATIM/FIXED/LPC),
partitioned Rice residual, all decorrelation modes. Bit-exact vs FFmpeg.

## M2 — Bindings + SDK ✅
N-API crate (`flac-node`) + dual ESM/CJS TypeScript SDK published as
`@kryxjs/codecs-flac`. `decode()` returns interleaved `Int32Array` PCM + stream
info; 7 prebuilt platforms; integration suite bit-exact vs FFmpeg through the SDK.

## M3 — Robustness ✅
Header CRC-8 + frame CRC-16 verification (decode rejects corrupt streams).
Metadata: VORBIS_COMMENT tags, PICTURE cover art, SEEKTABLE. `read_metadata`
(audio-free) and `decode_range` (sample-window decode with seek-table jump).
Surfaced through the SDK as `readMetadata` / `decodeRange` + `tags`/`pictures`.

## M4 — Encoder ✅
Lossless FLAC **encoder**: CONSTANT/FIXED/LPC/VERBATIM subframe search,
partitioned-Rice coding, per-frame stereo decorrelation (L/S, R/S, M/S), optional
VORBIS_COMMENT tags. Output is bit-exact in FFmpeg and, on the test signals,
slightly smaller than libFLAC at `-compression_level 8`. LPC: Welch window +
Levinson-Durbin + libFLAC-style quantization (order ≤ 12).

## M5 — Performance (in progress)
Measure first, then optimize; keep only what wins; stay portable and
dependency-free. The numbers and the decisions are in the changelog.
- **Phase 1** (0.3.1): Criterion harness; partitioned-Rice sum tree + analytic
  parameter (~11× encode); chunked bit reader.
- **Phase 2** (0.3.2): LPC order estimation from the Levinson error curve
  (~2.7× more, ~31× total); auto-vectorized autocorrelation (~3.9× on the
  kernel). Cross-language ceiling measured in C + AVX-512: portable Rust lands
  within ~15% on autocorrelation; the AVX-only LPC-residual win (~2.8×) was not
  shipped because the npm prebuilds target a generic baseline (a local
  `target-cpu=native` build unlocks it).
- **Phase 3** (0.3.3): `choose_fixed` via successive differences. Runtime AVX2
  dispatch for the LPC residual was built and measured on a music-like signal,
  then **removed** — the per-sample dot product is too short at FLAC's orders for
  SIMD to beat scalar. The real SIMD path (vectorize across output samples) is
  left for when it can be measured against real music.

## M6 — Robustness, streaming, WASM (in progress)
- **Done** (0.3.3): fuzz/robustness tests — decoder never panics on random /
  truncated / bit-flipped input; random-PCM round-trip is lossless across
  8–24-bit, mono/stereo.
- **Done** (0.4.0): the official FLAC testbench runs green — 64/64 subset files
  decode and MD5-verify, 64/64 re-encode losslessly, all malformed files handled.
  It found and fixed three real gaps: 32-bit audio (sample-size code 7), a panic
  on frames whose channel count disagreed with STREAMINFO, and files with junk
  (e.g. an ID3 tag) before the `fLaC` marker. Added MD5 verification end to end
  and wasted-bits coding in the encoder.
- **Done** (0.5.0): `StreamDecoder` — incremental decode with bounded memory,
  plus headerless (mid-broadcast) streams, which closes the corpus's last gap:
  both headerless test files decode, one verified bit-exact against FFmpeg.
  Encoding can now emit self-describing frames for broadcast.
- **Done** (0.6.0): mid-stream format changes — `StreamDecoder` follows a switch
  of sample rate, channel count or bit depth and reports each frame's own
  format. All four corpus files for this now decode to the last byte.
- **Done** (0.7.0): the write side caught up with the read side — SEEKTABLE and
  PICTURE writing, a `StreamEncoder` to match `StreamDecoder`, and
  `audio_offset` exposed so seek points are usable from JS.
- **Remaining**: a WASM target + npm entry point.

## M6 — Streaming + full conformance
Incremental/streaming decode (frame-by-frame, no full-file buffer), 24/32-bit
paths exercised, WASM target, fuzzing + the official FLAC test corpus.
