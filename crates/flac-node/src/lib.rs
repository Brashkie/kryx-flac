//! N-API bindings for @kryxjs/codecs-flac.
//!
//! A thin bridge over the pure-Rust `kryx-flac` decoder: decode a whole file or
//! a sample range to interleaved `Int32Array` PCM, or read just the metadata
//! (tags, cover art, seek table). JS↔native crossing is coarse (one call each).

use napi::bindgen_prelude::{Buffer, Int32Array};
use napi_derive::napi;

/// A VORBIS_COMMENT tag.
#[napi(object)]
pub struct FlacTag {
    /// Tag key, uppercased (e.g. `TITLE`, `ARTIST`).
    pub key: String,
    /// Tag value.
    pub value: String,
}

/// An attached picture (cover art).
#[napi(object)]
pub struct FlacPicture {
    /// Picture type per the FLAC/ID3 APIC list (3 = front cover, …).
    pub picture_type: u32,
    /// MIME type, e.g. `image/jpeg`.
    pub mime: String,
    /// UTF-8 description (often empty).
    pub description: String,
    /// Width in pixels (0 if unknown).
    pub width: u32,
    /// Height in pixels (0 if unknown).
    pub height: u32,
    /// Color depth in bits per pixel (0 if unknown).
    pub depth: u32,
    /// Number of colors used, for indexed images (0 otherwise).
    pub colors: u32,
    /// Raw encoded image bytes.
    pub data: Buffer,
}

/// A seek point from the SEEKTABLE.
#[napi(object)]
pub struct FlacSeekPoint {
    /// First interchannel sample in the target frame.
    pub sample: f64,
    /// Byte offset of the target frame from the first audio frame.
    pub offset: f64,
    /// Number of samples in the target frame.
    pub frame_samples: u32,
}

/// The result of decoding a FLAC stream (whole file or a range).
#[napi(object)]
pub struct DecodedFlac {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Number of channels.
    pub channels: u32,
    /// Bits per sample declared by the stream.
    pub bits_per_sample: u32,
    /// Total interchannel samples declared in STREAMINFO (0 if unknown).
    pub total_samples: f64,
    /// Number of interchannel samples actually returned.
    pub frame_count: u32,
    /// Interleaved samples: `ch0[0], ch1[0], …, ch0[1], …` as signed i32.
    pub samples: Int32Array,
    /// VORBIS_COMMENT tags.
    pub tags: Vec<FlacTag>,
    /// Attached pictures (cover art, etc.).
    pub pictures: Vec<FlacPicture>,
}

/// Stream metadata without any decoded audio.
#[napi(object)]
pub struct FlacMetadata {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Number of channels.
    pub channels: u32,
    /// Bits per sample declared by the stream.
    pub bits_per_sample: u32,
    /// Total interchannel samples declared in STREAMINFO (0 if unknown).
    pub total_samples: f64,
    /// VORBIS_COMMENT vendor string.
    pub vendor: String,
    /// VORBIS_COMMENT tags.
    pub tags: Vec<FlacTag>,
    /// Attached pictures (cover art, etc.).
    pub pictures: Vec<FlacPicture>,
    /// Seek points declared in the SEEKTABLE (placeholders removed).
    pub seek_points: Vec<FlacSeekPoint>,
    /// Lowercase hex MD5 of the unencoded audio from STREAMINFO; empty when the
    /// encoder recorded none.
    pub md5: String,
    /// Byte offset where the audio frames begin. Seek point offsets are
    /// relative to this, so a caller doing its own seeking needs both.
    pub audio_offset: f64,
}

fn map_tags(tags: Vec<(String, String)>) -> Vec<FlacTag> {
    tags.into_iter()
        .map(|(key, value)| FlacTag { key, value })
        .collect()
}

fn map_pictures(pics: Vec<kryx_flac::Picture>) -> Vec<FlacPicture> {
    pics.into_iter()
        .map(|p| FlacPicture {
            picture_type: p.picture_type,
            mime: p.mime,
            description: p.description,
            width: p.width,
            height: p.height,
            depth: p.depth,
            colors: p.colors,
            data: p.data.into(),
        })
        .collect()
}

fn into_decoded(audio: kryx_flac::FlacAudio) -> DecodedFlac {
    let frame_count = audio.frame_count() as u32;
    let sample_rate = audio.info.sample_rate;
    let channels = audio.info.channels as u32;
    let bits_per_sample = audio.info.bits_per_sample as u32;
    let total_samples = audio.info.total_samples as f64;
    let interleaved = audio.interleaved();
    DecodedFlac {
        sample_rate,
        channels,
        bits_per_sample,
        total_samples,
        frame_count,
        samples: Int32Array::new(interleaved),
        tags: map_tags(audio.tags),
        pictures: map_pictures(audio.pictures),
    }
}

/// Decode a complete FLAC file to interleaved PCM (CRC-verified).
#[napi]
pub fn decode(input: Buffer) -> napi::Result<DecodedFlac> {
    let audio =
        kryx_flac::decode(input.as_ref()).map_err(|e| napi::Error::from_reason(e.to_string()))?;
    Ok(into_decoded(audio))
}

/// Decode only the interchannel samples `[start, start + count)`, using the
/// seek table when present. `start` and `count` are sample indices.
#[napi]
pub fn decode_range(input: Buffer, start: f64, count: f64) -> napi::Result<DecodedFlac> {
    let audio = kryx_flac::decode_range(input.as_ref(), start as u64, count as u64)
        .map_err(|e| napi::Error::from_reason(e.to_string()))?;
    Ok(into_decoded(audio))
}

/// Read the stream's metadata (tags, pictures, seek table) without decoding
/// audio. Cheap: stops at the first audio frame.
#[napi]
pub fn read_metadata(input: Buffer) -> napi::Result<FlacMetadata> {
    let m = kryx_flac::read_metadata(input.as_ref())
        .map_err(|e| napi::Error::from_reason(e.to_string()))?;
    Ok(FlacMetadata {
        sample_rate: m.stream_info.sample_rate,
        channels: m.stream_info.channels as u32,
        bits_per_sample: m.stream_info.bits_per_sample as u32,
        total_samples: m.stream_info.total_samples as f64,
        vendor: m.vendor,
        audio_offset: m.audio_offset as f64,
        tags: map_tags(m.tags),
        pictures: map_pictures(m.pictures),
        md5: if m.stream_info.md5 == [0u8; 16] {
            String::new()
        } else {
            m.stream_info
                .md5
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        },
        seek_points: m
            .seek_points
            .into_iter()
            .map(|p| FlacSeekPoint {
                sample: p.sample as f64,
                offset: p.offset as f64,
                frame_samples: p.frame_samples as u32,
            })
            .collect(),
    })
}

/// Options for [`encode`].
#[napi(object)]
pub struct EncodeOptions {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Bits per sample (4..=32).
    pub bits_per_sample: u32,
    /// Samples per block per channel (default 4096 when omitted or 0).
    pub block_size: Option<u32>,
    /// VORBIS_COMMENT tags to embed.
    pub tags: Option<Vec<FlacTag>>,
    /// Write the sample rate and bit depth into every frame header, so a
    /// decoder joining mid-stream can play it without the file header.
    pub self_describing_frames: Option<bool>,
    /// Cover art and other images to embed as PICTURE blocks.
    pub pictures: Option<Vec<FlacPicture>>,
    /// Roughly how often to place a seek point, in seconds. Omitted means one
    /// per second; `0` writes no SEEKTABLE. Points snap to frame boundaries.
    pub seek_interval_seconds: Option<f64>,
}

/// Translate the JS-facing options into the core ones.
fn core_options(opts: &EncodeOptions) -> kryx_flac::EncodeOptions {
    let mut core = kryx_flac::EncodeOptions::new(opts.sample_rate, opts.bits_per_sample as u8);
    if let Some(bs) = opts.block_size {
        if bs > 0 {
            core.block_size = bs;
        }
    }
    if let Some(tags) = &opts.tags {
        core.tags = tags
            .iter()
            .map(|t| (t.key.clone(), t.value.clone()))
            .collect();
    }
    core.self_describing_frames = opts.self_describing_frames.unwrap_or(false);
    if let Some(pics) = &opts.pictures {
        core.pictures = pics
            .iter()
            .map(|p| kryx_flac::Picture {
                picture_type: p.picture_type,
                mime: p.mime.clone(),
                description: p.description.clone(),
                width: p.width,
                height: p.height,
                depth: p.depth,
                colors: p.colors,
                data: p.data.to_vec(),
            })
            .collect();
    }
    if let Some(secs) = opts.seek_interval_seconds {
        core.seek_interval_seconds = if secs > 0.0 { Some(secs as f32) } else { None };
    }
    core
}

/// Encode interleaved PCM (`ch0[0], ch1[0], …`) to a complete FLAC file.
#[napi]
pub fn encode(samples: Int32Array, channels: u32, opts: EncodeOptions) -> napi::Result<Buffer> {
    let core = core_options(&opts);
    let out = kryx_flac::encode_interleaved(samples.as_ref(), channels as usize, &core)
        .map_err(|e| napi::Error::from_reason(e.to_string()))?;
    Ok(out.into())
}

/// Byte offset of the STREAMINFO body in a stream from `FlacStreamEncoder`.
#[napi]
pub const STREAM_INFO_OFFSET: u32 = kryx_flac::STREAM_INFO_OFFSET as u32;

/// Incremental encoder: the counterpart to `FlacStreamDecoder`.
///
/// A live source has no total length or MD5 to put in the header, so both go
/// out as zero — which FLAC defines as "unknown". When the sink can seek,
/// `streamInfo()` returns the corrected 34-byte block to write back at
/// `STREAM_INFO_OFFSET` once the stream ends.
#[napi(js_name = "FlacStreamEncoder")]
pub struct FlacStreamEncoder {
    inner: kryx_flac::StreamEncoder,
    channels: u32,
}

#[napi]
impl FlacStreamEncoder {
    #[napi(constructor)]
    pub fn new(channels: u32, opts: EncodeOptions) -> napi::Result<Self> {
        let inner = kryx_flac::StreamEncoder::new(channels as usize, core_options(&opts))
            .map_err(|e| napi::Error::from_reason(e.to_string()))?;
        Ok(Self { inner, channels })
    }

    /// Accept interleaved samples and return the bytes that are now complete:
    /// the header on the first call, then one chunk per full block. Returns an
    /// empty buffer when the input did not complete a block.
    #[napi]
    pub fn feed(&mut self, samples: Int32Array) -> napi::Result<Buffer> {
        self.inner
            .feed_interleaved(samples.as_ref())
            .map(Into::into)
            .map_err(|e| napi::Error::from_reason(e.to_string()))
    }

    /// Flush the last partial block and close the stream.
    #[napi]
    pub fn finish(&mut self) -> napi::Result<Buffer> {
        self.inner
            .finish()
            .map(Into::into)
            .map_err(|e| napi::Error::from_reason(e.to_string()))
    }

    /// The corrected 34-byte STREAMINFO body, with the real sample count and
    /// MD5. Write it over the bytes at `STREAM_INFO_OFFSET` after `finish()`.
    #[napi(js_name = "streamInfo")]
    pub fn stream_info(&self) -> Buffer {
        self.inner.stream_info().into()
    }

    /// Interchannel samples accepted so far.
    #[napi(getter)]
    pub fn total_samples(&self) -> f64 {
        self.inner.total_samples() as f64
    }

    /// Channel count this encoder was built for.
    #[napi(getter)]
    pub fn channels(&self) -> u32 {
        self.channels
    }
}

/// Decode and check the audio against the MD5 stored in STREAMINFO — the same
/// integrity check `flac -t` performs. Returns `null` when the stream records
/// no MD5. Costs a full decode plus a hash, so it is a separate call.
#[napi]
pub fn verify(input: Buffer) -> napi::Result<Option<bool>> {
    let audio =
        kryx_flac::decode(input.as_ref()).map_err(|e| napi::Error::from_reason(e.to_string()))?;
    Ok(audio.verify_md5())
}

/// One frame produced by [`FlacStreamDecoder`].
#[napi(object)]
pub struct StreamFrame {
    /// Interleaved samples for this frame.
    pub samples: Int32Array,
    /// Number of channels.
    pub channels: u32,
    /// Number of interchannel samples in this frame.
    pub frame_count: u32,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Bits per sample.
    pub bits_per_sample: u32,
}

/// Incremental decoder: push bytes with `feed`, pull frames with `nextFrame`.
/// Memory stays bounded, so arbitrarily long streams decode without buffering
/// the whole file. Also handles headerless (mid-broadcast) streams.
#[napi]
pub struct FlacStreamDecoder {
    inner: kryx_flac::StreamDecoder,
}

#[napi]
impl FlacStreamDecoder {
    /// A decoder waiting for input.
    #[napi(constructor)]
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            inner: kryx_flac::StreamDecoder::new(),
        }
    }

    /// Add freshly received bytes.
    #[napi]
    pub fn feed(&mut self, chunk: Buffer) {
        self.inner.feed(chunk.as_ref());
    }

    /// Declare that no more bytes are coming.
    #[napi]
    pub fn finish(&mut self) {
        self.inner.finish();
    }

    /// The next complete frame, or `null` when more input is needed (or the
    /// stream is drained after `finish()`).
    #[napi]
    pub fn next_frame(&mut self) -> napi::Result<Option<StreamFrame>> {
        match self.inner.next_frame() {
            Err(e) => Err(napi::Error::from_reason(e.to_string())),
            Ok(None) => Ok(None),
            Ok(Some(f)) => {
                let channels = f.channels.len() as u32;
                let frame_count = f.len() as u32;
                Ok(Some(StreamFrame {
                    samples: Int32Array::new(f.interleaved()),
                    channels,
                    frame_count,
                    sample_rate: f.sample_rate,
                    bits_per_sample: f.bits_per_sample as u32,
                }))
            }
        }
    }

    /// Whether the stream had no `fLaC` header and was read from frames alone.
    #[napi(getter)]
    pub fn headerless(&self) -> bool {
        self.inner.is_headerless()
    }

    /// Bytes buffered but not yet decoded.
    #[napi(getter)]
    pub fn buffered(&self) -> u32 {
        self.inner.buffered() as u32
    }
}

/// Version of the native `kryx-flac` core crate.
#[napi]
pub fn core_version() -> String {
    kryx_flac::VERSION.to_string()
}
