//! Robustness / fuzz-style tests: the decoder must never panic on malformed or
//! truncated input (only return `Err`), and the encoder→decoder round trip must
//! be lossless for arbitrary PCM. Deterministic PRNG so failures reproduce.

use kryx_flac::{decode, decode_range, encode, read_metadata, EncodeOptions};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn range(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[test]
fn decode_random_bytes_never_panics() {
    let mut rng = Rng(0x1234_5678);
    for _ in 0..20_000 {
        let len = rng.range(400) + 1;
        let buf: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        // Must return (Ok or Err), never panic / overflow.
        let _ = decode(&buf);
        let _ = read_metadata(&buf);
        let _ = decode_range(&buf, rng.range(10_000) as u64, rng.range(10_000) as u64);
    }
}

#[test]
fn decode_random_bytes_with_valid_magic_never_panics() {
    // Prefix with "fLaC" so the parser goes deeper into metadata/frames.
    let mut rng = Rng(0xDEAD_BEEF);
    for _ in 0..20_000 {
        let len = rng.range(400);
        let mut buf = vec![0x66u8, 0x4C, 0x61, 0x43];
        buf.extend((0..len).map(|_| rng.next() as u8));
        let _ = decode(&buf);
        let _ = read_metadata(&buf);
    }
}

#[test]
fn truncating_a_valid_stream_never_panics() {
    // Build a real stream, then feed every truncation length.
    let n = 5000;
    let ch: Vec<i32> = (0..n).map(|i| (i * 31) % 4000 - 2000).collect();
    let flac = encode(&[ch.clone(), ch], &EncodeOptions::new(44_100, 16)).unwrap();
    for cut in 0..flac.len() {
        let _ = decode(&flac[..cut]);
    }
}

#[test]
fn flipping_bits_never_panics() {
    let n = 3000;
    let ch: Vec<i32> = (0..n).map(|i| (i * 7) % 2000 - 1000).collect();
    let flac = encode(&[ch], &EncodeOptions::new(22_050, 16)).unwrap();
    let mut rng = Rng(0xABCD);
    for _ in 0..5_000 {
        let mut bad = flac.clone();
        let pos = rng.range(bad.len());
        bad[pos] ^= 1 << rng.range(8);
        let _ = decode(&bad); // Err (CRC) or Ok, never panic.
    }
}

#[test]
fn roundtrip_random_pcm_is_lossless() {
    let mut rng = Rng(0x0C0FFEE);
    for _ in 0..200 {
        let bps = [8u8, 12, 16, 20, 24][rng.range(5)];
        let channels = rng.range(2) + 1; // 1 or 2
        let n = rng.range(3000) + 1;
        // Samples must fit in `bps` bits: value in [-2^(bps-1), 2^(bps-1)-1].
        let span = 1u64 << bps;
        let limit = 1i64 << (bps - 1);
        let planar: Vec<Vec<i32>> = (0..channels)
            .map(|_| {
                (0..n)
                    .map(|_| ((rng.next() % span) as i64 - limit) as i32)
                    .collect()
            })
            .collect();
        let opts = EncodeOptions::new(44_100, bps);
        let flac = encode(&planar, &opts).expect("encode");
        let back = decode(&flac).expect("decode");
        assert_eq!(back.channels, planar, "bps={bps} ch={channels} n={n}");
    }
}
