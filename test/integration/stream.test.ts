import { describe, expect, it } from 'vitest'

// Streaming integration: feeding a file in small chunks must reproduce exactly
// what a whole-buffer decode produces, through the real compiled addon.
import { StreamDecoder, decode, encode } from '../../src/index.js'

function makePcm(n: number): Int32Array {
  const s = new Int32Array(n * 2)
  for (let i = 0; i < n; i++) {
    s[i * 2] = ((i * 13) % 3000) - 1500
    s[i * 2 + 1] = Math.round(Math.sin(i * 0.03) * 7000)
  }
  return s
}

function drain(dec: InstanceType<typeof StreamDecoder>, out: number[]) {
  for (let f = dec.nextFrame(); f !== null; f = dec.nextFrame()) {
    out.push(...f.samples)
  }
}

describe('StreamDecoder (integration, real addon)', () => {
  it('chunked streaming matches a whole-buffer decode', () => {
    const pcm = makePcm(6000)
    const flac = encode(pcm, 2, { sampleRate: 44100, bitsPerSample: 16 })
    const whole = [...decode(flac).samples]

    for (const size of [1, 13, 512, 100000]) {
      const dec = new StreamDecoder()
      const out: number[] = []
      for (let i = 0; i < flac.length; i += size) {
        dec.feed(flac.subarray(i, i + size))
        drain(dec, out)
      }
      dec.finish()
      drain(dec, out)
      expect(out).toEqual(whole)
    }
  })

  it('reports stream shape on each frame', () => {
    const pcm = makePcm(3000)
    const flac = encode(pcm, 2, { sampleRate: 48000, bitsPerSample: 16 })
    const dec = new StreamDecoder()
    dec.feed(flac)
    dec.finish()
    const f = dec.nextFrame()
    expect(f).not.toBeNull()
    expect(f?.sampleRate).toBe(48000)
    expect(f?.channels).toBe(2)
    expect(f?.bitsPerSample).toBe(16)
    expect(dec.headerless).toBe(false)
  })

  it('decodes a headerless stream when frames are self-describing', () => {
    const pcm = makePcm(4000)
    const flac = encode(pcm, 2, {
      sampleRate: 44100,
      bitsPerSample: 16,
      selfDescribingFrames: true,
    })
    // Cut everything before the first frame sync: a mid-broadcast join.
    let start = 0
    for (let i = 0; i + 1 < flac.length; i++) {
      if (flac[i] === 0xff && (flac[i + 1] & 0xfc) === 0xf8) {
        start = i
        break
      }
    }
    const dec = new StreamDecoder()
    dec.feed(flac.subarray(start))
    dec.finish()
    const out: number[] = []
    drain(dec, out)
    expect(dec.headerless).toBe(true)
    expect(out).toEqual([...pcm])
  })
})
