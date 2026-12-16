# Changelog

## [0.7.0] — 2026-12-15

The write side now reaches as far as the read side. Until this release the
decoder could parse SEEKTABLE and PICTURE blocks that the encoder could not
produce, so our own files were unseekable and a decode/re-encode cycle silently
dropped the cover art. Both gaps are closed, and there is now a streaming
encoder to match `StreamDecoder`.

### Added
- **SEEKTABLE writing.** `EncodeOptions.seek_interval_seconds` / SDK
  `seekIntervalSeconds` places a seek point roughly every N seconds (default:
  one per second; `None`/`0` writes no table). Points snap to frame boundaries,
  and each costs 18 bytes — 5.4 kB for a five-minute track, which buys seeking
  that does not scan from the start of the file.
- **PICTURE writing.** `EncodeOptions.pictures` / SDK `pictures` embeds cover
  art, so images now survive a decode and re-encode. Verified byte for byte,
  and ffmpeg reads the result as a proper attached picture stream.
- **`StreamEncoder`** (SDK `StreamEncoder`, napi `FlacStreamEncoder`): the
  counterpart to `StreamDecoder`. `feed` takes audio as it arrives and returns
  complete frames; `finish` flushes the last partial block. A live source has no
  total length or MD5 for the header, so both go out as zero — which the format
  defines as "unknown". When the sink can seek, `stream_info()` returns the
  corrected 34-byte STREAMINFO body to write back at `STREAM_INFO_OFFSET`, after
  which the file verifies and declares its length. No SEEKTABLE is written: its
  offsets point at frames that do not exist when the header goes out.
- **`FlacMetadata.audio_offset`** / SDK `audioOffset` — the byte offset where
  the frames begin. Seek point offsets are relative to it, so without this a JS
  caller could read `seekPoints` but not use them.
- `Default` for `EncodeOptions` (44.1 kHz, 16-bit), so `..Default::default()`
  works.

### Changed
- Metadata blocks are emitted through one writer that sets the "last block" flag
  on whichever block ends up last. It used to be decided at each call site,
  which is how adding a block would have truncated the chain.
- `PERF.md` is gone; its measurements and the decisions behind them live in
  these changelog entries and in the README.

### Verified
- Ten new Rust tests covering seek-point placement (every offset must land on a
  frame sync), range decoding served by the table, picture round-trips, multiple
  pictures with a valid block chain, and the streaming encoder across chunk
  sizes of 1, 7, 1000, 4095, 4097 and 13 000 samples.
- Seven new integration tests over the real addon, including the patched
  STREAMINFO becoming verifiable.
- The official IETF corpus still passes: 64/64 decode and MD5-verify, 64/64
  re-encode losslessly, faulty files rejected without panics.
- ffmpeg decodes the new output to the exact expected byte count and extracts
  the embedded cover.

## [0.6.0] — 2026-12-14

Mid-stream format changes (M6 complete, apart from WASM).

### Added
- **A stream may now change sample rate, channel count or bit depth between
  frames.** `StreamDecoder` decodes each frame on its own terms and reports the
  format that frame declared (`Frame.sample_rate`, `Frame.bits_per_sample`,
  `Frame.channels.len()`), so a consumer can follow the change. The SDK's
  `StreamFrame` already carries those fields, so JS gets this for free.
- `tests/conformance.rs` now streams the corpus's `uncommon/` directory and
  requires every file to be consumed completely without error.

### Fixed
- A frame's bit depth was reported from STREAMINFO instead of from the frame,
  so a stream that changed depth was described wrongly (the audio itself was
  decoded at the right depth).
- Whole-buffer `decode` still rejects frames that disagree with STREAMINFO — it
  returns one `StreamInfo` and cannot represent a change — but that check no
  longer applies to streaming, which can.

### Corpus status
All four mid-stream-change files (`01 changing samplerate`, `02 increasing
channels`, `03 decreasing channels`, `04 changing bitdepth`) now decode to the
last byte, reporting 1→2→6 channels, 16→8→24 bits and four sample rates
respectively. These files carry no MD5 and reference decoders disagree on them
(FFmpeg stops at the first bit-depth change), so the contract here is complete
consumption with correct per-frame formats, not bit-exactness.

## [0.5.0] — 2026-12-14

Streaming (M6): decode incrementally, and play streams that have no file header.

### Added
- **`StreamDecoder`** — push bytes with `feed`, pull frames with `next_frame`.
  Memory stays bounded by one frame plus what is buffered, so arbitrarily long
  streams decode without holding the file. Exposed in the SDK as a
  `StreamDecoder` class (`feed` / `nextFrame` / `finish`, `headerless`,
  `buffered`).
- **Headerless streams**: a capture that joins mid-broadcast — no `fLaC` marker,
  no STREAMINFO — now decodes by taking the stream's parameters from the first
  frame header. This closes the last gap the official corpus reported: both
  headerless test files decode, and file 10 is bit-exact against FFmpeg.
- **`EncodeOptions.self_describing_frames`** (`selfDescribingFrames` in the SDK):
  write the sample rate and bit depth into every frame header, so what we encode
  can itself be joined mid-stream. Off by default, so output is unchanged.
- `FrameHeader.sample_rate` is now parsed rather than discarded.

### Changed
- Frame decoding was split into a strict variant that propagates errors (so the
  streaming decoder can tell "feed me more" from "corrupt") and the lenient
  wrapper whole-buffer decoding uses. A short read at the end of a buffer now
  ends decoding cleanly instead of erroring.

## [0.4.0] — 2026-12-14

Conformance (M6): validated against the official FLAC decoder testbench, which
found three real gaps — all fixed.

### Added
- **MD5 integrity verification**, the FLAC spec's own check (what `flac -t`
  does): `StreamInfo.md5`, `FlacAudio::audio_md5()` / `verify_md5()`, and
  `verify()` in the SDK; `readMetadata().md5` exposes the stored digest as hex.
  MD5 is implemented in-crate (RFC 1321, tested against its vectors) — still no
  dependencies.
- **The encoder now records the audio MD5**, so streams it writes verify in any
  decoder, ours included.
- **Wasted-bits coding** in the encoder: samples sharing trailing zero bits are
  shifted before coding. On the corpus's wasted-bits file this cut our output
  from 471 KB to 271 KB (−42%).
- `tests/conformance.rs` + `scripts/conformance.sh`: runs the official testbench
  (~440 MB, CC0, not vendored — the tests skip when it is absent).

### Fixed
- **32-bit audio**: sample-size code 7 was treated as reserved; it is 32 bits per
  RFC 9639. Such files failed to decode at all.
- **Panic on malformed streams**: a frame whose channel count disagreed with
  STREAMINFO produced ragged channels and an out-of-bounds index. Such frames are
  now rejected, and `frame_count()` is clamped to the shortest channel.
- **Junk before the `fLaC` marker** is now skipped, so files carrying an ID3 tag
  (common in the wild) decode instead of being rejected.

### Conformance status
64/64 official subset files decode and MD5-verify, and all 64 re-encode
losslessly through our encoder. All 11 malformed files are rejected or flagged,
none crash. Known gaps: headerless (multicast) streams with no `fLaC` marker, and
streams that change sample rate/channels/bit depth mid-stream.

## [0.3.3] — 2026-12-13

Robustness (M6 start) and a measured-then-rejected SIMD experiment (M5 phase 3).
No API or format change; output stays bit-identical and FFmpeg-conformant.

### Added
- `tests/robustness.rs`: fuzz-style coverage — the decoder is proven never to
  panic on random, truncated or bit-flipped input (only `Err`), and random valid
  PCM (8/12/16/20/24-bit, mono/stereo) round-trips losslessly.

### Changed
- `choose_fixed` evaluates the FIXED orders with successive in-place differences
  instead of recomputing each polynomial (fewer ops, one allocation).

### Notes
- A runtime-dispatched AVX2 LPC-residual kernel was built, measured and
  **removed**: at FLAC's predictor orders the per-sample dot product is too short
  for SIMD to win, so it was slower than scalar. `#![forbid(unsafe_code)]` kept.
  On a music-like signal the encoder is still smaller than libFLAC `-8`
  (45.5% vs 46.4%).

## [0.3.2] — 2026-12-12

Performance (M5, phase 2): profiled, then optimized the encoder's hot path.
No API or format change; output stays bit-identical and FFmpeg-conformant, and
the compression ratio is within ≤0.6 pp (still better than libFLAC `-8`).

### Changed
- **Encoder ~2.7× faster again (~31× over 0.3.0):** LPC now estimates the best
  order from the Levinson error curve and evaluates the actual coded size for
  only that order ± 1, instead of all 12 orders.
- **Auto-vectorized autocorrelation:** four independent partial sums let the
  inner product vectorize (~3.9× on the kernel), in safe portable Rust.

### Notes
- Recorded the method, measurements and the cross-language (C + AVX-512)
  ceiling analysis behind what shipped and what was dropped. A local
  `RUSTFLAGS="-C target-cpu=native"` build unlocks the AVX ceiling; it is not the
  default because such a binary only runs on CPUs with those features.

## [0.3.1] — 2026-11-21

Performance (M5, phase 1): measured, then optimized. No API or format change;
output stays bit-identical and FFmpeg-conformant.

### Added
- Criterion benchmark harness (`cargo bench`) for encode + decode throughput.

### Changed
- **Encoder ~11× faster**: the partitioned-Rice search now computes per-partition
  zig-zag sums once and merges them up the partition-order tree, with an O(1)
  analytic parameter estimate per `k` (libFLAC-style) instead of 31 full passes
  per partition. On a 1 s 44.1 kHz stereo signal: ~215 ms → ~19 ms. Compression
  ratio unchanged (still slightly better than libFLAC `-8` on the test signals).
- **Decoder faster bit reader**: `read` consumes whole byte chunks and
  `read_unary` scans bytes with `leading_zeros`, instead of bit by bit.

## [0.3.0] — 2026-11-21

Fourth milestone (M4): a lossless FLAC **encoder**.

### Added
- `encode(channels, opts)` / `encode_interleaved(...)` in the core, and
  `encode(samples, channels, opts)` in the SDK — produce a complete, valid FLAC
  stream that FFmpeg decodes bit-exact.
- Per-subframe search over CONSTANT, FIXED (orders 0–4) and LPC (up to order 12,
  Welch-windowed autocorrelation + Levinson-Durbin + libFLAC-style coefficient
  quantization), falling back to VERBATIM, with a partitioned-Rice parameter
  search (5-bit params).
- Per-frame stereo decorrelation: independent / left-side / right-side /
  mid-side, chosen by coded size.
- Optional VORBIS_COMMENT tags via `EncodeOptions.tags`.
- `BitWriter`, `crc` reused for header CRC-8 / frame CRC-16 on write.
- Tests: encode→decode round-trips (lossless) over real + synthetic audio, tag
  round-trip; validated bit-exact through FFmpeg and competitive with libFLAC at
  `-compression_level 8` on the test signals.

## [0.2.0] — 2026-11-19

Third milestone (M3): robustness — CRC verification, metadata, and seeking.

### Added
- **CRC verification**: every frame's header CRC-8 and footer CRC-16 are checked
  while decoding; `decode` now returns `CrcMismatch` on a corrupt stream.
- **Metadata**: VORBIS_COMMENT tags, PICTURE (cover art) and SEEKTABLE are parsed
  and surfaced on `FlacAudio` / the decode result (`tags`, `pictures`).
- `readMetadata(bytes)` — read tags, pictures and seek points without decoding
  any audio.
- `decodeRange(bytes, start, count)` — decode only a sample window, using the
  seek table to jump when present.
- Core API: `read_metadata`, `decode_range`, `FlacMetadata`, `Picture`,
  `SeekPoint`, `FlacAudio::tag()`.
- Conformance fixtures: a tagged file with embedded PNG cover art, a file with a
  real (CRC-validated) seek table, and a corrupted file — tags/pictures/seeking
  verified and CRC corruption detected, at both the Rust and SDK layers.

## [0.1.0] — 2026-11-19

Second milestone (M2): the decoder shipped to Node.js.

### Added
- N-API crate (`flac-node`) bridging the pure-Rust core; `decode(Buffer)`
  returns `{ sampleRate, channels, bitsPerSample, totalSamples, frameCount,
  samples }` with `samples` an interleaved `Int32Array`, plus `coreVersion()`.
- TypeScript SDK `@kryxjs/codecs-flac` (dual ESM + CJS): `decode(Uint8Array |
  Buffer) -> DecodedFlac` and `VERSION`.
- Prebuilt binaries for 7 platforms (win x64/arm64, mac x64/arm64, linux
  x64-gnu/musl, arm64-gnu); CI + release workflows (toolchain pinned 1.90.0).
- Tests: unit suite (native mocked) + integration suite decoding real FLAC
  through the SDK, **bit-exact vs FFmpeg**. Bilingual README.

## [0.1.0-M1] — 2026-11-19

First milestone: a pure-Rust FLAC **decoder** core, zero third-party deps.

### Added
- `decode(&[u8]) -> FlacAudio` — full in-memory FLAC → planar `i32` PCM, with
  `FlacAudio::interleaved()` and `frame_count()`.
- `StreamInfo` (sample rate, channels, bits per sample, total samples, block sizes).
- Bit reader (MSB-first), STREAMINFO parsing, frame headers (UTF-8 coded number),
  CONSTANT/VERBATIM/FIXED/LPC subframes, partitioned Rice residual (+ escape),
  and left/side, right/side, mid/side decorrelation.
- Conformance tests: three real FLAC files decoded **bit-exact vs FFmpeg**
  (CONSTANT, high-entropy mono, stereo with decorrelation) + bit-reader/UTF-8 units.

### Deferred
- Encoder, frame-CRC verification, metadata beyond STREAMINFO, seeking,
  streaming/incremental decode (later milestones).
