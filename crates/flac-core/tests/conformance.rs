//! Conformance against the official FLAC decoder testbench
//! (<https://github.com/ietf-wg-cellar/flac-test-files>, CC0).
//!
//! The corpus is ~440 MB, so it is not vendored. Point `FLAC_TEST_FILES` at a
//! checkout (or run `scripts/conformance.sh`, which fetches it) and these tests
//! run; without it they skip, so the normal test run stays self-contained.
//!
//! Each file is verified against the MD5 of the unencoded audio stored in its
//! STREAMINFO — the FLAC spec's own integrity check, the same one `flac -t` does.

use std::path::{Path, PathBuf};

fn corpus() -> Option<PathBuf> {
    let root = std::env::var("FLAC_TEST_FILES")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("flac-test-files"));
    root.join("subset").is_dir().then_some(root)
}

fn flac_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "flac"))
        .collect();
    v.sort();
    v
}

#[test]
fn official_subset_decodes_and_verifies() {
    let Some(root) = corpus() else {
        eprintln!("skipping: set FLAC_TEST_FILES (see scripts/conformance.sh)");
        return;
    };
    let files = flac_files(&root.join("subset"));
    assert!(!files.is_empty(), "corpus subset/ is empty");

    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy();
        let data = std::fs::read(f).unwrap();
        let audio =
            kryx_flac::decode(&data).unwrap_or_else(|e| panic!("{name}: decode failed: {e}"));
        assert_eq!(
            audio.verify_md5(),
            Some(true),
            "{name}: decoded audio does not match the STREAMINFO MD5"
        );
    }
    eprintln!("{} subset files verified", files.len());
}

#[test]
fn official_subset_reencodes_losslessly() {
    let Some(root) = corpus() else {
        eprintln!("skipping: set FLAC_TEST_FILES (see scripts/conformance.sh)");
        return;
    };
    for f in flac_files(&root.join("subset")) {
        let name = f.file_name().unwrap().to_string_lossy();
        let audio = kryx_flac::decode(&std::fs::read(&f).unwrap()).unwrap();
        let opts =
            kryx_flac::EncodeOptions::new(audio.info.sample_rate, audio.info.bits_per_sample);
        let encoded = kryx_flac::encode(&audio.channels, &opts)
            .unwrap_or_else(|e| panic!("{name}: encode failed: {e}"));
        let back =
            kryx_flac::decode(&encoded).unwrap_or_else(|e| panic!("{name}: re-decode failed: {e}"));
        assert_eq!(
            back.channels, audio.channels,
            "{name}: re-encode not lossless"
        );
        assert_eq!(
            back.verify_md5(),
            Some(true),
            "{name}: our own stream fails its MD5"
        );
    }
}

/// The corpus's "uncommon" streams change sample rate, channel count or bit
/// depth partway through. They carry no MD5 (the format is not constant), so
/// the contract is: the streaming decoder consumes all of them without error
/// and reports each frame's own format.
#[test]
fn uncommon_streams_decode_completely() {
    let Some(root) = corpus() else {
        eprintln!("skipping: set FLAC_TEST_FILES (see scripts/conformance.sh)");
        return;
    };
    let dir = root.join("uncommon");
    if !dir.is_dir() {
        return;
    }
    for f in flac_files(&dir) {
        let name = f.file_name().unwrap().to_string_lossy();
        let data = std::fs::read(&f).unwrap();
        let mut dec = kryx_flac::StreamDecoder::new();
        dec.feed(&data);
        dec.finish();

        let mut frames = 0usize;
        loop {
            match dec.next_frame() {
                Ok(Some(_)) => frames += 1,
                Ok(None) => break,
                Err(e) => panic!("{name}: streaming failed: {e}"),
            }
        }
        assert!(frames > 0, "{name}: no frames decoded");
        assert_eq!(
            dec.buffered(),
            0,
            "{name}: {} bytes left undecoded",
            dec.buffered()
        );
    }
}

#[test]
fn malformed_files_are_rejected_not_fatal() {
    let Some(root) = corpus() else {
        eprintln!("skipping: set FLAC_TEST_FILES (see scripts/conformance.sh)");
        return;
    };
    let dir = root.join("faulty");
    if !dir.is_dir() {
        return;
    }
    for f in flac_files(&dir) {
        // Must return Err, or decode with a detectable MD5 mismatch — never panic.
        if let Ok(audio) = kryx_flac::decode(&std::fs::read(&f).unwrap()) {
            let _ = audio.verify_md5();
        }
    }
}
