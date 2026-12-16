//! @kryxjs/codecs-flac — a dependency-free FLAC codec.
//
// Pure-Rust decoder and encoder (no third-party, no vendored C) through N-API.
// `decode` returns interleaved PCM + stream info, tags and cover art;
// `decodeRange` seeks; `readMetadata` skips the audio; `encode` writes FLAC.

import { type DecodedFlac, type EncodeOptions, type FlacMetadata, native } from './native.js'

export type {
  DecodedFlac,
  EncodeOptions,
  StreamDecoderInstance,
  StreamEncoderInstance,
  StreamFrame,
  FlacMetadata,
  FlacPicture,
  FlacSeekPoint,
  FlacTag,
} from './native.js'

/** Coerce any byte source to a Buffer view without copying when possible. */
function toBuffer(data: Uint8Array): Buffer {
  return Buffer.isBuffer(data) ? data : Buffer.from(data.buffer, data.byteOffset, data.byteLength)
}

/**
 * Decode a complete FLAC file to interleaved `Int32Array` PCM, verifying every
 * frame's CRC. Accepts a `Buffer` or any `Uint8Array`.
 */
export function decode(data: Uint8Array): DecodedFlac {
  return native.decode(toBuffer(data))
}

/**
 * Decode only the interchannel samples `[start, start + count)`, using the
 * stream's seek table when present. `start` and `count` are sample indices.
 */
export function decodeRange(data: Uint8Array, start: number, count: number): DecodedFlac {
  return native.decodeRange(toBuffer(data), start, count)
}

/**
 * Read the stream's metadata (tags, cover art, seek table) without decoding
 * any audio. Much cheaper than {@link decode} for tag/art readers.
 */
export function readMetadata(data: Uint8Array): FlacMetadata {
  return native.readMetadata(toBuffer(data))
}

/**
 * Encode interleaved PCM (`ch0[0], ch1[0], …`) to a complete FLAC file,
 * returning the bytes as a `Buffer`. Lossless; picks per-frame stereo
 * decorrelation and the cheapest subframe (CONSTANT / FIXED / LPC / VERBATIM).
 */
export function encode(samples: Int32Array, channels: number, opts: EncodeOptions): Buffer {
  return native.encode(samples, channels, opts)
}

/**
 * Decode and check the audio against the MD5 recorded in the stream — the same
 * integrity check `flac -t` performs. Returns `null` if the file records no MD5.
 */
export function verify(data: Uint8Array): boolean | null {
  return native.verify(toBuffer(data))
}

/**
 * Incremental decoder: push bytes with `feed`, pull frames with `nextFrame`.
 * Memory stays bounded by one frame plus what is buffered, so arbitrarily long
 * streams decode without holding the whole file. Headerless (mid-broadcast)
 * streams work too — their parameters come from the frame headers.
 *
 * ```ts
 * const dec = new StreamDecoder()
 * for await (const chunk of nodeStream) {
 *   dec.feed(chunk)
 *   for (let f = dec.nextFrame(); f; f = dec.nextFrame()) play(f.samples)
 * }
 * dec.finish()
 * for (let f = dec.nextFrame(); f; f = dec.nextFrame()) play(f.samples)
 * ```
 */
export const StreamDecoder = native.FlacStreamDecoder

/**
 * Incremental encoder: push samples with `feed`, close with `finish`.
 *
 * A live source has no total length or MD5 to put in the header, so FLAC's
 * "unknown" values (zero) go out instead. If your sink can seek, write
 * `streamInfo()` over the 34 bytes at {@link STREAM_INFO_OFFSET} once the
 * stream ends and the file becomes verifiable and self-describing.
 *
 * No SEEKTABLE is written, because its byte offsets point at frames that do
 * not exist yet when the header goes out. Use {@link encode} when the whole
 * signal is in hand and seek points matter.
 *
 * ```ts
 * const enc = new StreamEncoder(2, { sampleRate: 48000, bitsPerSample: 16 })
 * const parts: Buffer[] = []
 * for await (const block of pcmSource) parts.push(enc.feed(block))
 * parts.push(enc.finish())
 * const file = Buffer.concat(parts)
 * enc.streamInfo().copy(file, STREAM_INFO_OFFSET)
 * ```
 */
export const StreamEncoder = native.FlacStreamEncoder

/**
 * Byte offset of the STREAMINFO body in a stream from {@link StreamEncoder}:
 * four bytes of `fLaC` marker plus a four-byte block header.
 */
export const STREAM_INFO_OFFSET = native.STREAM_INFO_OFFSET

/** Version of the `@kryxjs/codecs-flac` package. */
export const VERSION = '0.7.0'
