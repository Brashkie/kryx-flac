# Performance — method and measurements

The rule here is the project's: **measure first, keep only what wins, stay
portable and dependency-free, reach the hardware limit where it's reachable.**
Every change below was benchmarked (`cargo bench`, Criterion) on a 1 s
44.1 kHz stereo signal, and anything that didn't earn its place was dropped.

## Where it stands

| | baseline (0.3.0) | now (0.3.2) | speedup |
|---|---|---|---|
| encode (1 s stereo) | ~215 ms | **~7 ms** | **~31×** |
| decode (1 s stereo) | ~1.48 ms | **~1.15 ms** | ~1.3× |

Compression ratio is unchanged and still slightly better than FFmpeg/libFLAC
at `-compression_level 8`; FFmpeg decodes every output bit-exact.

## What shipped, and why (M5)

1. **Partitioned-Rice sum tree + analytic parameter** (phase 1). The old search
   made 31 full passes per partition; now per-partition zig-zag sums are
   computed once and merged up the partition-order tree, with an O(1) estimate
   `count*(1+k) + (sum>>k)` per `k` (libFLAC-style). ~11× on encode.
2. **LPC order estimation.** Instead of coding the residual for all 12 orders,
   the order is estimated from the Levinson error curve
   (`n·½·log2(err/n)`) and only that order ± 1 are actually evaluated.
   ~2.7× more on encode, for ≤0.6 pp of ratio.
3. **Auto-vectorized autocorrelation.** Four independent partial sums let the
   inner product vectorize (a plain `sum()` reduction does not): the kernel
   went 30.4 µs → 7.9 µs (~3.9×), in safe, portable Rust.
4. **Chunked bit reader** (phase 1): `read` consumes whole byte chunks and
   `read_unary` uses `leading_zeros`, instead of bit by bit.

All of this is safe Rust — no `unsafe`, no third-party crates, no extra
toolchain.

## Cross-language ceiling (measured, then decided)

To know the hardware ceiling, the two hot kernels were also written in C and
compiled with `-O3 -march=native` (AVX-512 on the test box):

| kernel | Rust (portable) | C + AVX-512 | decision |
|---|---|---|---|
| autocorrelation | 7.9 µs | 6.7 µs | portable Rust is within ~15% → **keep Rust** |
| LPC residual | ~8–10 µs | 3.6 µs | AVX ~2.8×, but needs AVX-only binaries → **not shipped** |

The npm prebuilds target a generic x86-64/arm64 baseline, so an AVX-only kernel
can't ship in them without runtime CPU dispatch — cost the gain doesn't justify
today. A portable multi-accumulator rewrite of the LPC residual was tried and
**removed**: it did not beat the scalar version (the `i64` dot product doesn't
vectorize on the SSE2 baseline).

**If you build locally and want the AVX ceiling**, compile with native codegen:

```sh
RUSTFLAGS="-C target-cpu=native" npm run build   # or: cargo build --release
```

This unlocks AVX/FMA for the autocorrelation and residual loops on your own CPU.
It is intentionally **not** the default, because the result only runs on CPUs
with the same features.

## M5 phase 3 — runtime SIMD, measured then dropped

Phase 2 left one open question: ship an AVX path in the generic binary via
runtime dispatch (`is_x86_feature_detected!`), to get the LPC-residual win into
the prebuilds. Phase 3 built it and measured it — on a **music-like** signal
(harmonics + vibrato + tremolo + noise, 10 s stereo), not just pure tones:

- Ratio on that signal: **kryx 45.5% vs FFmpeg/libFLAC `-8` 46.4%** — still ahead.
- A runtime-dispatched AVX2 residual kernel (`vpmuldq`, bit-exact with scalar)
  was implemented and benchmarked. It was **slower**, not faster: at FLAC's
  typical predictor orders (8–12) each residual sample is a short dot product,
  so the per-sample vector setup / store / horizontal-sum costs more than the
  8–12 scalar multiplies it replaces. SIMD needs long vectors; this isn't one.

Per the project rule — **what doesn't win is removed** — the AVX2 kernel was
deleted and `#![forbid(unsafe_code)]` kept. The real SIMD path for LPC would
vectorize **across output samples** (compute 4–8 residuals at once with
broadcast coefficients), a larger kernel worth doing only against real music and
measured against this scalar baseline. Recorded here so it isn't re-litigated.

Also in phase 3: `choose_fixed` now evaluates the five FIXED orders with
successive in-place differences (the k-th difference *is* the order-k residual)
instead of recomputing each polynomial — fewer ops, one allocation.

## M6 (in progress) — robustness and portability

- **Fuzz/robustness tests** (`tests/robustness.rs`): the decoder is run over tens
  of thousands of random, magic-prefixed, truncated and bit-flipped inputs and
  must only ever return `Err`, never panic or overflow; plus a property test that
  random valid PCM (8/12/16/20/24-bit, mono/stereo) round-trips losslessly.
- **Official corpus** (0.4.0): the FLAC decoder testbench runs green — 64/64
  subset files decode and MD5-verify, 64/64 re-encode losslessly. It found three
  real bugs that synthetic signals and fuzzing had missed: 32-bit audio was
  unsupported, a channel-count mismatch panicked, and junk before the `fLaC`
  marker was rejected. Worth more than any micro-optimization this milestone.
- Remaining: incremental/streaming decode, and a WASM target and npm entry.
