import { describe, expect, it } from 'vitest'

// The write side through the real addon: SEEKTABLE, PICTURE and the streaming
// encoder must produce files our own decoder reads back unchanged.
import {
  STREAM_INFO_OFFSET,
  StreamEncoder,
  decode,
  encode,
  readMetadata,
  verify,
} from '../../src/index.js'

const SR = 48_000

function pcm(frames: number, channels = 2): Int32Array {
  const out = new Int32Array(frames * channels)
  for (let i = 0; i < frames; i++) {
    for (let c = 0; c < channels; c++) {
      out[i * channels + c] = ((i * (c + 7)) % 4001) - 2000
    }
  }
  return out
}

const coverBytes = Buffer.from(Array.from({ length: 2048 }, (_, i) => (i * 37) % 251))

describe('seek table (integration, real addon)', () => {
  it('writes one point per second by default, all on frame boundaries', () => {
    const file = encode(pcm(SR * 4), 2, { sampleRate: SR, bitsPerSample: 16 })
    const meta = readMetadata(file)

    expect(meta.seekPoints.length).toBeGreaterThanOrEqual(3)
    let previous = -1
    for (const p of meta.seekPoints) {
      expect(p.sample).toBeGreaterThan(previous)
      previous = p.sample
      const at = meta.audioOffset + p.offset
      expect(file[at]).toBe(0xff)
      expect(file[at + 1] & 0xfc).toBe(0xf8)
    }
  })

  it('writes none when the interval is zero', () => {
    const file = encode(pcm(SR), 2, {
      sampleRate: SR,
      bitsPerSample: 16,
      seekIntervalSeconds: 0,
    })
    expect(readMetadata(file).seekPoints).toHaveLength(0)
  })

  it('honours a custom interval', () => {
    const dense = encode(pcm(SR * 2), 2, {
      sampleRate: SR,
      bitsPerSample: 16,
      seekIntervalSeconds: 0.25,
    })
    const sparse = encode(pcm(SR * 2), 2, {
      sampleRate: SR,
      bitsPerSample: 16,
      seekIntervalSeconds: 2,
    })
    expect(readMetadata(dense).seekPoints.length).toBeGreaterThan(
      readMetadata(sparse).seekPoints.length,
    )
  })
})

describe('pictures (integration, real addon)', () => {
  it('embeds cover art that reads back byte for byte', () => {
    const file = encode(pcm(4096), 2, {
      sampleRate: SR,
      bitsPerSample: 16,
      tags: [{ key: 'ARTIST', value: 'Brashkie' }],
      pictures: [
        {
          pictureType: 3,
          mime: 'image/png',
          description: 'portada',
          width: 64,
          height: 64,
          depth: 24,
          colors: 0,
          data: coverBytes,
        },
      ],
    })

    const meta = readMetadata(file)
    expect(meta.pictures).toHaveLength(1)
    const pic = meta.pictures[0]
    expect(pic.pictureType).toBe(3)
    expect(pic.mime).toBe('image/png')
    expect(pic.description).toBe('portada')
    expect([pic.width, pic.height, pic.depth, pic.colors]).toEqual([64, 64, 24, 0])
    expect(Buffer.compare(pic.data, coverBytes)).toBe(0)
    expect(meta.tags).toEqual([{ key: 'ARTIST', value: 'Brashkie' }])
  })

  it('survives a decode and re-encode cycle', () => {
    const original = encode(pcm(SR), 2, {
      sampleRate: SR,
      bitsPerSample: 16,
      tags: [{ key: 'TITLE', value: 'ida' }],
      pictures: [
        {
          pictureType: 3,
          mime: 'image/png',
          description: '',
          width: 1,
          height: 1,
          depth: 24,
          colors: 0,
          data: coverBytes,
        },
      ],
    })

    const meta = readMetadata(original)
    const audio = decode(original)
    const again = encode(audio.samples, audio.channels, {
      sampleRate: audio.sampleRate,
      bitsPerSample: audio.bitsPerSample,
      tags: meta.tags,
      pictures: meta.pictures,
    })

    const back = readMetadata(again)
    expect(back.tags).toEqual(meta.tags)
    expect(Buffer.compare(back.pictures[0].data, coverBytes)).toBe(0)
    expect(decode(again).samples).toEqual(audio.samples)
  })
})

describe('StreamEncoder (integration, real addon)', () => {
  it('is lossless across chunks that do not align to the block size', () => {
    const frames = SR * 2 + 333
    const samples = pcm(frames)
    const enc = new StreamEncoder(2, { sampleRate: SR, bitsPerSample: 16 })
    expect(enc.channels).toBe(2)

    const parts: Buffer[] = []
    let pos = 0
    for (const step of [1, 1000, 4095, 4097, 9000]) {
      while (pos < frames) {
        const k = Math.min(step, frames - pos)
        parts.push(enc.feed(samples.subarray(pos * 2, (pos + k) * 2)))
        pos += k
        if (step !== 9000) break
      }
      if (pos >= frames) break
    }
    parts.push(enc.finish())

    const file = Buffer.concat(parts)
    expect(enc.totalSamples).toBe(frames)

    const meta = readMetadata(file)
    expect(meta.totalSamples).toBe(0) // a live stream declares no length
    expect(verify(file)).toBeNull() // and no MD5 to check against

    expect(decode(file).samples).toEqual(samples)
  })

  it('becomes verifiable once STREAMINFO is patched back in', () => {
    const frames = SR + 71
    const samples = pcm(frames)
    const enc = new StreamEncoder(2, { sampleRate: SR, bitsPerSample: 16 })
    const file = Buffer.concat([enc.feed(samples), enc.finish()])

    const info = enc.streamInfo()
    expect(info).toHaveLength(34)
    info.copy(file, STREAM_INFO_OFFSET)

    expect(readMetadata(file).totalSamples).toBe(frames)
    expect(verify(file)).toBe(true)
    expect(decode(file).samples).toEqual(samples)
  })

  it('rejects shapes it cannot encode', () => {
    expect(() => new StreamEncoder(0, { sampleRate: SR, bitsPerSample: 16 })).toThrow()
    expect(() => new StreamEncoder(9, { sampleRate: SR, bitsPerSample: 16 })).toThrow()
    const enc = new StreamEncoder(2, { sampleRate: SR, bitsPerSample: 16 })
    expect(() => enc.feed(new Int32Array(3))).toThrow()
  })
})
