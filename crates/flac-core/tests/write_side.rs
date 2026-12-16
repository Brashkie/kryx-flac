//! The write side must reach as far as the read side: everything the decoder
//! can parse, the encoder can produce. These tests cover SEEKTABLE, PICTURE and
//! the streaming encoder.

use kryx_flac::{
    decode, decode_range, encode, read_metadata, EncodeOptions, Picture, StreamEncoder,
    STREAM_INFO_OFFSET,
};

const SR: u32 = 48_000;

/// Five seconds of two-channel audio, generated without floating point so the
/// fixture is identical everywhere.
fn signal(n: usize) -> Vec<Vec<i32>> {
    (0..2)
        .map(|c| {
            (0..n)
                .map(|i| (((i * (c + 7)) % 4001) as i32) - 2000)
                .collect()
        })
        .collect()
}

fn cover() -> Picture {
    Picture {
        picture_type: 3,
        mime: "image/png".into(),
        description: "portada".into(),
        width: 64,
        height: 64,
        depth: 24,
        colors: 0,
        data: (0..4096).map(|i| ((i * 37) % 251) as u8).collect(),
    }
}

#[test]
fn seek_points_land_on_real_frames() {
    let chans = signal(SR as usize * 5);
    let opts = EncodeOptions::new(SR, 16);
    let bytes = encode(&chans, &opts).expect("encode");
    let meta = read_metadata(&bytes).expect("metadata");

    // One per second by default, give or take the frame the point snaps to.
    assert!(
        meta.seek_points.len() >= 4,
        "got {} points",
        meta.seek_points.len()
    );

    for p in &meta.seek_points {
        let at = meta.audio_offset + p.offset as usize;
        // A frame begins with the 14-bit sync code 0b11111111111110.
        assert_eq!(
            bytes[at], 0xFF,
            "point at sample {} is not on a frame",
            p.sample
        );
        assert_eq!(
            bytes[at + 1] & 0xFC,
            0xF8,
            "point at sample {} is not on a frame",
            p.sample
        );
        assert!(p.frame_samples > 0);
    }

    // Sample numbers must increase, which is what lets a decoder bisect.
    for w in meta.seek_points.windows(2) {
        assert!(w[1].sample > w[0].sample);
    }
}

#[test]
fn seek_table_actually_serves_a_range_decode() {
    let chans = signal(SR as usize * 3);
    let bytes = encode(&chans, &EncodeOptions::new(SR, 16)).expect("encode");

    let start = SR as u64 * 2;
    let got = decode_range(&bytes, start, 1000).expect("range");
    for (c, ch) in got.channels.iter().enumerate() {
        assert_eq!(
            &ch[..1000],
            &chans[c][start as usize..start as usize + 1000]
        );
    }
}

#[test]
fn no_seek_table_when_turned_off() {
    let chans = signal(SR as usize);
    let mut opts = EncodeOptions::new(SR, 16);
    opts.seek_interval_seconds = None;
    let bytes = encode(&chans, &opts).expect("encode");
    assert!(read_metadata(&bytes)
        .expect("metadata")
        .seek_points
        .is_empty());
}

#[test]
fn pictures_survive_a_round_trip() {
    let chans = signal(4096);
    let mut opts = EncodeOptions::new(SR, 16);
    opts.pictures = vec![cover()];
    opts.tags = vec![("ARTIST".into(), "Brashkie".into())];

    let bytes = encode(&chans, &opts).expect("encode");
    let meta = read_metadata(&bytes).expect("metadata");

    assert_eq!(meta.pictures.len(), 1);
    let got = &meta.pictures[0];
    let want = cover();
    assert_eq!(got.picture_type, want.picture_type);
    assert_eq!(got.mime, want.mime);
    assert_eq!(got.description, want.description);
    assert_eq!(
        (got.width, got.height, got.depth, got.colors),
        (64, 64, 24, 0)
    );
    assert_eq!(got.data, want.data, "image bytes changed");
    assert_eq!(
        meta.tags,
        vec![("ARTIST".to_string(), "Brashkie".to_string())]
    );
}

#[test]
fn decode_then_reencode_keeps_every_block() {
    // The asymmetry this release closes: a decode/re-encode cycle used to drop
    // the cover art and the seek table, because the encoder could not write
    // them back.
    let chans = signal(SR as usize * 2);
    let mut opts = EncodeOptions::new(SR, 16);
    opts.pictures = vec![cover()];
    opts.tags = vec![("TITLE".into(), "ida".into())];
    let first = encode(&chans, &opts).expect("encode");

    let meta = read_metadata(&first).expect("metadata");
    let audio = decode(&first).expect("decode");

    let mut again = EncodeOptions::new(audio.info.sample_rate, audio.info.bits_per_sample);
    again.tags = meta.tags.clone();
    again.pictures = meta.pictures.clone();
    let second = encode(&audio.channels, &again).expect("re-encode");

    let back = read_metadata(&second).expect("metadata 2");
    assert_eq!(back.tags, meta.tags);
    assert_eq!(back.pictures.len(), 1);
    assert_eq!(back.pictures[0].data, meta.pictures[0].data);
    assert!(!back.seek_points.is_empty());
    assert_eq!(decode(&second).expect("decode 2").channels, chans);
}

#[test]
fn multiple_pictures_and_block_chain_stays_valid() {
    // Three pictures plus tags plus a seek table: the "last block" flag must
    // land on the final one, or the decoder walks into the audio.
    let chans = signal(4096);
    let mut opts = EncodeOptions::new(SR, 16);
    opts.tags = vec![("A".into(), "1".into())];
    opts.pictures = (0..3)
        .map(|k| {
            let mut p = cover();
            p.picture_type = k + 1;
            p.data = vec![k as u8; 128];
            p
        })
        .collect();

    let bytes = encode(&chans, &opts).expect("encode");
    let meta = read_metadata(&bytes).expect("metadata");
    assert_eq!(meta.pictures.len(), 3);
    for (k, p) in meta.pictures.iter().enumerate() {
        assert_eq!(p.picture_type, k as u32 + 1);
        assert_eq!(p.data, vec![k as u8; 128]);
    }
    assert_eq!(decode(&bytes).expect("decode").channels, chans);
}

#[test]
fn stream_encoder_is_lossless_across_ragged_chunks() {
    let n = SR as usize * 3 + 777; // deliberately not a multiple of the block
    let chans = signal(n);
    let mut enc = StreamEncoder::new(2, EncodeOptions::new(SR, 16)).expect("new");

    let mut out = Vec::new();
    let mut pos = 0;
    for step in [1, 7, 1000, 4095, 4097, 13_000].iter().cycle() {
        if pos >= n {
            break;
        }
        let k = (*step).min(n - pos);
        let part: Vec<Vec<i32>> = chans.iter().map(|c| c[pos..pos + k].to_vec()).collect();
        out.extend_from_slice(&enc.feed(&part).expect("feed"));
        pos += k;
    }
    out.extend_from_slice(&enc.finish().expect("finish"));

    let meta = read_metadata(&out).expect("metadata");
    assert_eq!(
        meta.stream_info.total_samples, 0,
        "a live stream declares no length"
    );
    assert_eq!(
        meta.stream_info.md5, [0u8; 16],
        "a live stream declares no MD5"
    );

    let audio = decode(&out).expect("decode");
    assert_eq!(audio.channels, chans, "stream encode lost samples");
    assert_eq!(audio.verify_md5(), None, "no MD5 to verify against yet");
}

#[test]
fn patching_stream_info_makes_the_file_verifiable() {
    let n = SR as usize + 123;
    let chans = signal(n);
    let mut enc = StreamEncoder::new(2, EncodeOptions::new(SR, 16)).expect("new");
    let mut out = enc.feed(&chans).expect("feed");
    out.extend_from_slice(&enc.finish().expect("finish"));

    let info = enc.stream_info();
    assert_eq!(info.len(), 34);
    out[STREAM_INFO_OFFSET..STREAM_INFO_OFFSET + 34].copy_from_slice(&info);

    let meta = read_metadata(&out).expect("metadata");
    assert_eq!(meta.stream_info.total_samples, n as u64);
    let audio = decode(&out).expect("decode");
    assert_eq!(
        audio.verify_md5(),
        Some(true),
        "patched MD5 does not match the audio"
    );
    assert_eq!(audio.channels, chans);
}

#[test]
fn stream_encoder_rejects_bad_shapes() {
    assert!(StreamEncoder::new(0, EncodeOptions::new(SR, 16)).is_err());
    assert!(StreamEncoder::new(9, EncodeOptions::new(SR, 16)).is_err());
    assert!(StreamEncoder::new(2, EncodeOptions::new(SR, 3)).is_err());

    let mut enc = StreamEncoder::new(2, EncodeOptions::new(SR, 16)).expect("new");
    assert!(
        enc.feed(&[vec![0; 10]]).is_err(),
        "wrong channel count accepted"
    );
    assert!(
        enc.feed(&[vec![0; 10], vec![0; 9]]).is_err(),
        "ragged chunk accepted"
    );
    assert!(
        enc.feed_interleaved(&[0, 0, 0]).is_err(),
        "odd interleaved length accepted"
    );
}

#[test]
fn encode_options_default_is_usable() {
    let opts = EncodeOptions::default();
    assert_eq!((opts.sample_rate, opts.bits_per_sample), (44_100, 16));
    let chans = signal(2048);
    assert_eq!(
        decode(&encode(&chans, &opts).expect("encode"))
            .expect("decode")
            .channels,
        chans
    );
}
