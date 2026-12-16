//! Incremental (streaming) decoding: feed bytes as they arrive, pull frames as
//! they complete. Memory stays bounded by one frame plus whatever is buffered,
//! so arbitrarily long streams decode without holding the file.
//!
//! It also handles **headerless** streams — a capture that begins partway into
//! a broadcast, with no `fLaC` marker and no STREAMINFO — by taking the stream's
//! parameters from the first frame header it can parse.

use crate::bitreader::BitReader;
use crate::decoder::decode_frame_strict;
use crate::error::{FlacError, Result};
use crate::frame::{read_frame_header, ChannelAssignment};
use crate::metadata::{read_until_audio, FlacMetadata, StreamInfo};

/// One decoded frame: planar samples plus the format they were decoded at.
#[derive(Debug, Clone)]
pub struct Frame {
    /// One sample vector per channel, all the same length.
    pub channels: Vec<Vec<i32>>,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Bits per sample.
    pub bits_per_sample: u8,
}

impl Frame {
    /// Number of interchannel samples in this frame.
    pub fn len(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }

    /// Whether the frame carries no samples.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Channel-interleaved samples: `ch0[0], ch1[0], …`.
    pub fn interleaved(&self) -> Vec<i32> {
        let n = self.len();
        let mut out = Vec::with_capacity(n * self.channels.len());
        for i in 0..n {
            for ch in &self.channels {
                out.push(ch[i]);
            }
        }
        out
    }
}

/// Push bytes in with [`feed`](StreamDecoder::feed), pull frames out with
/// [`next_frame`](StreamDecoder::next_frame).
///
/// ```
/// use kryx_flac::{encode, EncodeOptions, StreamDecoder};
/// let pcm = vec![(0..4000).map(|i| ((i * 13) % 900) - 450).collect::<Vec<i32>>()];
/// let bytes = encode(&pcm, &EncodeOptions::new(44_100, 16)).unwrap();
///
/// let mut dec = StreamDecoder::new();
/// let mut out: Vec<i32> = Vec::new();
/// for chunk in bytes.chunks(100) {
///     dec.feed(chunk);
///     while let Some(frame) = dec.next_frame().unwrap() {
///         out.extend(&frame.channels[0]);
///     }
/// }
/// dec.finish();
/// while let Some(frame) = dec.next_frame().unwrap() {
///     out.extend(&frame.channels[0]);
/// }
/// assert_eq!(out, pcm[0]);
/// ```
#[derive(Debug, Default)]
pub struct StreamDecoder {
    buf: Vec<u8>,
    pos: usize,
    info: Option<StreamInfo>,
    metadata: Option<FlacMetadata>,
    headerless: bool,
    input_ended: bool,
}

/// Bytes kept before the buffer is compacted.
const COMPACT_THRESHOLD: usize = 1 << 16;

impl StreamDecoder {
    /// A decoder waiting for input.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add freshly received bytes.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// Declare that no more bytes are coming, so a partial trailing frame is
    /// discarded instead of waited on.
    pub fn finish(&mut self) {
        self.input_ended = true;
    }

    /// Stream parameters, once enough of the header (or the first frame, for a
    /// headerless stream) has arrived.
    pub fn stream_info(&self) -> Option<&StreamInfo> {
        self.info.as_ref()
    }

    /// Metadata (tags, pictures, seek points); `None` for headerless streams.
    pub fn metadata(&self) -> Option<&FlacMetadata> {
        self.metadata.as_ref()
    }

    /// Whether the stream had no `fLaC` header and was read from frames alone.
    pub fn is_headerless(&self) -> bool {
        self.headerless
    }

    /// Bytes buffered but not yet decoded.
    pub fn buffered(&self) -> usize {
        self.buf.len() - self.pos
    }

    /// Decode the next complete frame.
    ///
    /// `Ok(None)` means "nothing available right now" — feed more bytes, or, if
    /// [`finish`](StreamDecoder::finish) was called, the stream is drained.
    /// An `Err` means the stream is corrupt.
    pub fn next_frame(&mut self) -> Result<Option<Frame>> {
        if self.info.is_none() && !self.try_init()? {
            return Ok(None);
        }
        let info = self.info.expect("initialized above");

        if self.buffered() == 0 {
            return Ok(None);
        }

        // A stream may change rate, channel count or bit depth between frames,
        // so each frame is decoded on its own terms and reports its own format.
        let mut r = BitReader::new(&self.buf[self.pos..]);
        match decode_frame_strict(&mut r, &info, false) {
            Ok(f) => {
                let consumed = r.byte_pos();
                self.pos += consumed;
                self.compact();
                let sample_rate = if f.sample_rate != 0 {
                    f.sample_rate
                } else {
                    info.sample_rate
                };
                Ok(Some(Frame {
                    channels: f.channels,
                    sample_rate,
                    bits_per_sample: f.bits_per_sample as u8,
                }))
            }
            // Ran out of bytes mid-frame, or the tail isn't a frame: wait for
            // more input, or stop if there will be none.
            Err(FlacError::UnexpectedEof) | Err(FlacError::BadSync) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Establish the stream parameters. Returns false when more input is needed.
    fn try_init(&mut self) -> Result<bool> {
        let data = &self.buf[self.pos..];
        if data.len() < 4 {
            return Ok(false);
        }

        // Normal stream: a "fLaC" marker, possibly after an ID3 tag or junk.
        if data.windows(4).any(|w| w == b"fLaC") {
            let mut r = BitReader::new(data);
            return match read_until_audio(&mut r) {
                Ok(meta) => {
                    self.pos += r.byte_pos();
                    self.info = Some(meta.stream_info);
                    self.metadata = Some(meta);
                    self.compact();
                    Ok(true)
                }
                // The metadata block is not fully buffered yet.
                Err(FlacError::UnexpectedEof) => Ok(false),
                Err(e) => Err(e),
            };
        }

        // Headerless stream: take the parameters from the first frame header.
        if let Some(offset) = find_frame_sync(data) {
            let probe = &data[offset..];
            let scratch = StreamInfo::default();
            let mut r = BitReader::new(probe);
            match read_frame_header(&mut r, &scratch) {
                Ok(header) => {
                    if header.sample_rate == 0 || header.bits_per_sample == 0 {
                        return Err(FlacError::Reserved(
                            "headerless stream without an explicit rate or bit depth",
                        ));
                    }
                    let channels = match header.channels {
                        ChannelAssignment::Independent(n) => n,
                        _ => 2,
                    };
                    self.info = Some(StreamInfo {
                        sample_rate: header.sample_rate,
                        channels,
                        bits_per_sample: header.bits_per_sample as u8,
                        ..StreamInfo::default()
                    });
                    self.headerless = true;
                    self.pos += offset;
                    self.compact();
                    return Ok(true);
                }
                Err(FlacError::UnexpectedEof) => return Ok(false),
                Err(_) => {}
            }
        }

        if self.input_ended {
            return Err(FlacError::BadMagic);
        }
        Ok(false)
    }

    /// Drop consumed bytes once enough have piled up.
    fn compact(&mut self) {
        if self.pos >= COMPACT_THRESHOLD {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
    }
}

/// First byte offset that looks like a frame sync (`0b11111111 111110xx`).
fn find_frame_sync(data: &[u8]) -> Option<usize> {
    data.windows(2)
        .position(|w| w[0] == 0xFF && (w[1] & 0xFC) == 0xF8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{encode, EncodeOptions};

    fn signal(n: usize) -> Vec<Vec<i32>> {
        let l: Vec<i32> = (0..n).map(|i| ((i * 13) % 3000) as i32 - 1500).collect();
        let r: Vec<i32> = (0..n).map(|i| ((i * 7) % 2000) as i32 - 1000).collect();
        vec![l, r]
    }

    /// Streaming in arbitrary chunk sizes must equal a whole-buffer decode.
    #[test]
    fn chunked_feed_matches_whole_decode() {
        let pcm = signal(9000);
        let bytes = encode(&pcm, &EncodeOptions::new(44_100, 16)).unwrap();

        for chunk_size in [1usize, 7, 64, 1000, 65536] {
            let mut dec = StreamDecoder::new();
            let mut out: Vec<Vec<i32>> = vec![Vec::new(), Vec::new()];
            for chunk in bytes.chunks(chunk_size) {
                dec.feed(chunk);
                while let Some(f) = dec.next_frame().unwrap() {
                    for (dst, src) in out.iter_mut().zip(f.channels) {
                        dst.extend(src);
                    }
                }
            }
            dec.finish();
            while let Some(f) = dec.next_frame().unwrap() {
                for (dst, src) in out.iter_mut().zip(f.channels) {
                    dst.extend(src);
                }
            }
            assert_eq!(out, pcm, "chunk size {chunk_size}");
            assert_eq!(dec.stream_info().unwrap().sample_rate, 44_100);
        }
    }

    /// A capture that starts mid-stream, with no marker and no STREAMINFO.
    #[test]
    fn headerless_stream_decodes_from_frame_headers() {
        let pcm = signal(5000);
        let mut opts = EncodeOptions::new(44_100, 16);
        opts.self_describing_frames = true; // what a broadcast would send
        let bytes = encode(&pcm, &opts).unwrap();

        // Drop everything before the first frame: a mid-broadcast join.
        let start = find_frame_sync(&bytes).expect("a frame sync");
        let mut dec = StreamDecoder::new();
        dec.feed(&bytes[start..]);
        dec.finish();

        let mut out: Vec<Vec<i32>> = vec![Vec::new(), Vec::new()];
        while let Some(f) = dec.next_frame().unwrap() {
            assert_eq!(f.sample_rate, 44_100);
            assert_eq!(f.bits_per_sample, 16);
            for (dst, src) in out.iter_mut().zip(f.channels) {
                dst.extend(src);
            }
        }
        assert!(dec.is_headerless());
        assert_eq!(out, pcm, "headerless decode must be sample-exact");
    }

    /// Self-describing frames must still decode normally and stay lossless.
    #[test]
    fn self_describing_frames_roundtrip() {
        let pcm = signal(4096);
        let mut opts = EncodeOptions::new(48_000, 24);
        opts.self_describing_frames = true;
        let bytes = encode(&pcm, &opts).unwrap();
        let audio = crate::decode(&bytes).unwrap();
        assert_eq!(audio.channels, pcm);
        assert_eq!(audio.verify_md5(), Some(true));
    }

    /// A stream may change rate, channels or bit depth between frames; each
    /// frame must decode on its own terms and report its own format.
    #[test]
    fn format_can_change_mid_stream() {
        // Two self-describing encodes of different shapes, spliced together.
        let mono: Vec<Vec<i32>> = vec![(0..4096).map(|i| ((i * 11) % 900) - 450).collect()];
        let stereo = signal(4096);

        let mut a_opts = EncodeOptions::new(44_100, 16);
        a_opts.self_describing_frames = true;
        let mut b_opts = EncodeOptions::new(22_050, 16);
        b_opts.self_describing_frames = true;

        let a = encode(&mono, &a_opts).unwrap();
        let b = encode(&stereo, &b_opts).unwrap();
        let b_start = find_frame_sync(&b).expect("frame sync");

        let mut spliced = a.clone();
        spliced.extend_from_slice(&b[b_start..]);

        let mut dec = StreamDecoder::new();
        dec.feed(&spliced);
        dec.finish();

        let mut shapes: Vec<(u32, usize)> = Vec::new();
        while let Some(f) = dec.next_frame().unwrap() {
            let shape = (f.sample_rate, f.channels.len());
            if shapes.last() != Some(&shape) {
                shapes.push(shape);
            }
        }
        assert_eq!(
            shapes,
            vec![(44_100, 1), (22_050, 2)],
            "the decoder should follow the format change"
        );
        assert_eq!(dec.buffered(), 0, "the whole stream should be consumed");
    }

    #[test]
    fn partial_input_waits_instead_of_failing() {
        let pcm = signal(4000);
        let bytes = encode(&pcm, &EncodeOptions::new(44_100, 16)).unwrap();
        let mut dec = StreamDecoder::new();
        dec.feed(&bytes[..bytes.len() / 3]);
        // Some frames may be ready; crucially nothing errors and it asks for more.
        while dec.next_frame().unwrap().is_some() {}
        assert!(dec.stream_info().is_some());
    }
}

/// Byte offset of the STREAMINFO body inside a stream produced by
/// [`StreamEncoder`]: four bytes of `fLaC` marker plus a four-byte block header.
pub const STREAM_INFO_OFFSET: usize = 8;

/// Incremental encoder: the counterpart to [`StreamDecoder`].
///
/// [`encode`](crate::encode) needs every sample up front, because STREAMINFO
/// carries the total length and the MD5 of the whole signal. A live source does
/// not have that, so this writes a header with both fields zeroed — which the
/// format defines as "unknown" — and emits complete frames as the audio arrives.
///
/// If the sink can seek, [`stream_info`](Self::stream_info) returns the
/// corrected 34-byte STREAMINFO body once the stream ends; writing it back at
/// [`STREAM_INFO_OFFSET`] turns the file into one a decoder can verify and
/// whose length it knows.
///
/// No SEEKTABLE is written: its byte offsets point into frames that do not
/// exist yet when the header goes out. Use [`encode`](crate::encode) when the
/// whole signal is in hand and seek points matter.
#[derive(Debug)]
pub struct StreamEncoder {
    opts: crate::EncodeOptions,
    nch: usize,
    /// Samples accepted but not yet long enough to fill a block.
    pending: Vec<Vec<i32>>,
    frame_number: u64,
    header_sent: bool,
    total: u64,
    /// Shortest block actually emitted; only the final frame can be short.
    min_block: u32,
    md5: crate::md5::Md5,
}

impl StreamEncoder {
    /// A new encoder for `channels` channels. Fails on the same grounds as
    /// [`encode`](crate::encode): channel count outside 1..=8, or a bit depth
    /// outside 4..=32.
    pub fn new(channels: usize, opts: crate::EncodeOptions) -> Result<Self> {
        if channels == 0 || channels > 8 {
            return Err(FlacError::Reserved("channel count"));
        }
        if !(4..=32).contains(&opts.bits_per_sample) {
            return Err(FlacError::Reserved("bits per sample"));
        }
        let block = opts.block_size.max(16);
        Ok(Self {
            opts,
            nch: channels,
            pending: (0..channels).map(|_| Vec::new()).collect(),
            frame_number: 0,
            header_sent: false,
            total: 0,
            min_block: block,
            md5: crate::md5::Md5::new(),
        })
    }

    /// Samples per block.
    pub fn block_size(&self) -> u32 {
        self.opts.block_size.max(16)
    }

    /// Samples accepted so far.
    pub fn total_samples(&self) -> u64 {
        self.total
    }

    /// Accept planar audio and return whatever bytes are now complete: the
    /// header on the first call, then one chunk per full block. Returns an
    /// empty vector when the input did not complete a block.
    pub fn feed(&mut self, channels: &[Vec<i32>]) -> Result<Vec<u8>> {
        if channels.len() != self.nch {
            return Err(FlacError::Reserved("channel count"));
        }
        let n = channels[0].len();
        if channels.iter().any(|c| c.len() != n) {
            return Err(FlacError::Reserved("ragged channels"));
        }

        crate::encoder::md5_feed(&mut self.md5, channels, self.opts.bits_per_sample);
        self.total += n as u64;
        for (dst, src) in self.pending.iter_mut().zip(channels) {
            dst.extend_from_slice(src);
        }

        let mut out = self.header_if_needed();
        let bs = self.block_size() as usize;
        while self.pending[0].len() >= bs {
            out.extend_from_slice(&self.emit(bs));
            for ch in &mut self.pending {
                ch.drain(0..bs);
            }
        }
        Ok(out)
    }

    /// Accept interleaved audio (`ch0[0], ch1[0], …`).
    pub fn feed_interleaved(&mut self, samples: &[i32]) -> Result<Vec<u8>> {
        if samples.len() % self.nch != 0 {
            return Err(FlacError::Reserved("interleaved length"));
        }
        let n = samples.len() / self.nch;
        let mut planar: Vec<Vec<i32>> = (0..self.nch).map(|_| Vec::with_capacity(n)).collect();
        for (i, &s) in samples.iter().enumerate() {
            planar[i % self.nch].push(s);
        }
        self.feed(&planar)
    }

    /// Flush the last partial block and close the stream.
    pub fn finish(&mut self) -> Result<Vec<u8>> {
        let mut out = self.header_if_needed();
        let left = self.pending[0].len();
        if left > 0 {
            self.min_block = self.min_block.min(left as u32);
            out.extend_from_slice(&self.emit(left));
            for ch in &mut self.pending {
                ch.clear();
            }
        }
        Ok(out)
    }

    /// The corrected 34-byte STREAMINFO body, with the real sample count and
    /// MD5 filled in. Write it over the 34 bytes at [`STREAM_INFO_OFFSET`] of a
    /// stream you can seek back into; call it after [`finish`](Self::finish).
    pub fn stream_info(&self) -> Vec<u8> {
        crate::encoder::stream_info_only(
            &self.opts,
            self.nch,
            self.total,
            self.min_block,
            self.block_size(),
            self.md5.clone().finish(),
        )
    }

    fn header_if_needed(&mut self) -> Vec<u8> {
        if self.header_sent {
            return Vec::new();
        }
        self.header_sent = true;
        // Length and MD5 unknown: both zero, per the format.
        crate::encoder::header_bytes(
            &self.opts,
            self.nch,
            0,
            self.block_size(),
            self.block_size(),
            [0u8; 16],
        )
    }

    fn emit(&mut self, n: usize) -> Vec<u8> {
        let bytes = crate::encoder::encode_one_frame(
            &self.pending,
            0,
            n,
            self.opts.bits_per_sample as u32,
            self.nch,
            self.frame_number,
            &self.opts,
        );
        self.frame_number += 1;
        bytes
    }
}
