# kryx-flac · `@kryxjs/codecs-flac`

Un **decodificador FLAC sin dependencias** — el primer códec totalmente propio
del ecosistema multimedia [Kryx](https://github.com/Brashkie). Núcleo en Rust
puro, sin crates de terceros ni C incrustado: el formato FLAC implementado
directo desde la especificación, expuesto a Node.js mediante un binding N-API
delgado y un SDK dual ESM + CJS.

Validado **bit a bit contra FFmpeg** en archivos reales, en ambas capas (tests
de conformidad en Rust y la suite de integración en TypeScript).

> 🇬🇧 [Read me in English](./README.md)

## Instalación

```sh
npm install @kryxjs/codecs-flac
```

Se publican binarios precompilados para Windows (x64/arm64), macOS (x64/arm64) y
Linux (x64 gnu/musl, arm64 gnu). Sin paso de compilación y sin librería FLAC del
sistema.

## Uso

```ts
import { readFileSync } from 'node:fs'
import { decode } from '@kryxjs/codecs-flac'

const audio = decode(readFileSync('cancion.flac'))
// audio.sampleRate · audio.channels · audio.bitsPerSample
// audio.frameCount  · audio.totalSamples
// audio.samples → Int32Array, intercalado: ch0[0], ch1[0], ch0[1], …
```

`decode` acepta un `Buffer` o cualquier `Uint8Array`. En CommonJS es igual:

```js
const { decode } = require('@kryxjs/codecs-flac')
```

### Metadatos, seeking, CRC

```ts
import { readMetadata, decodeRange } from '@kryxjs/codecs-flac'

// Tags + carátula, sin decodificar audio:
const meta = readMetadata(buf)
meta.tags            // [{ key: 'TITLE', value: '…' }, …]
meta.pictures        // [{ mime, width, height, data: Buffer }, …]
meta.seekPoints      // [{ sample, offset, frameSamples }, …]

// Decodificar solo una ventana de muestras (usa el seek table si existe):
const slice = decodeRange(buf, 44_100, 1_000) // 1000 muestras desde 44 100
```

Se verifica el CRC-8 de cabecera y el CRC-16 de cada frame al decodificar;
`decode` lanza error si el stream está corrupto.

### Codificación

```ts
import { encode } from '@kryxjs/codecs-flac'

// PCM i32 intercalado: ch0[0], ch1[0], ch0[1], …
const flac = encode(samples, 2, { sampleRate: 44100, bitsPerSample: 16 })
```

Encoder lossless: por frame elige la mejor decorrelación estéreo (left/side,
right/side, mid/side) y el subframe más barato (CONSTANT, FIXED, LPC, VERBATIM)
con búsqueda de Rice particionado. En las señales de prueba su salida es algo
menor que FFmpeg/libFLAC con `-compression_level 8`, y FFmpeg la decodifica
bit a bit. Los `tags` opcionales se insertan como VORBIS_COMMENT.

## Qué decodifica

- Marca `fLaC` + STREAMINFO (otros bloques de metadatos se omiten)
- Cabeceras de frame (sync, tamaño de bloque, frecuencia, asignación de canales,
  profundidad de bits, número codificado UTF-8, CRC-8 leído)
- Los cuatro subframes: **CONSTANT, VERBATIM, FIXED, LPC**
- Residual **Rice** particionado (ambos métodos de parámetro + escape)
- Todos los modos de decorrelación entre canales: independiente, **left/side,
  right/side, mid/side**

## Núcleo en Rust

El decodificador se usa directamente como el crate `kryx-flac`:

```rust
let bytes = std::fs::read("cancion.flac")?;
let audio = kryx_flac::decode(&bytes)?;
let interleaved = audio.interleaved(); // Vec<i32>
```

## Compilar y probar

```sh
npm run build          # addon nativo (release) + bundle TS dual
npm run build:debug    # nativo sin optimizar, más rápido
npm test               # tests del núcleo Rust + vitest (unit + integración)
npm run lint           # biome
cargo bench -p kryx-flac   # throughput de encode + decode (Criterion)
```

### Streaming

Decodifica según llegan los bytes, sin cargar el archivo en memoria:

```ts
import { StreamDecoder } from '@kryxjs/codecs-flac'

const dec = new StreamDecoder()
for await (const chunk of readable) {
  dec.feed(chunk)
  for (let f = dec.nextFrame(); f; f = dec.nextFrame()) reproducir(f.samples)
}
dec.finish()
for (let f = dec.nextFrame(); f; f = dec.nextFrame()) reproducir(f.samples)
```

También reproduce streams **sin cabecera** — un capture que entra a mitad de
transmisión, sin marcador `fLaC` — tomando los parámetros de los headers de
frame. Para generar un stream así, codifica con `selfDescribingFrames: true`,
que escribe frecuencia y profundidad en cada frame.

Un stream puede además **cambiar de formato a mitad**: cada frame reporta su
propio `sampleRate`, `bitsPerSample` y número de canales, así el consumidor
sigue el cambio en vez de fallar. (El `decode` de buffer completo sí lo rechaza:
devuelve una sola descripción de stream y no puede representar el cambio.)

### Escribir metadatos

El encoder escribe todo lo que el decoder lee, así que un round trip no pierde
nada:

```ts
import { encode, readMetadata } from '@kryxjs/codecs-flac'

const file = encode(samples, 2, {
  sampleRate: 48000,
  bitsPerSample: 16,
  tags: [{ key: 'ARTIST', value: 'Brashkie' }],
  pictures: [
    { pictureType: 3, mime: 'image/jpeg', description: '', width: 600,
      height: 600, depth: 24, colors: 0, data: coverJpeg },
  ],
  seekIntervalSeconds: 1,   // por defecto; 0 no escribe SEEKTABLE
})
```

Por defecto se escribe una **SEEKTABLE** con un punto por segundo, cada uno
alineado a un borde de frame — así buscar dentro de un archivo nuestro no tiene
que escanear desde el principio. Cada punto cuesta 18 bytes (5.4 kB en un tema
de cinco minutos). Los offsets de los puntos son relativos a
`readMetadata(file).audioOffset`.

### Codificar un stream en vivo

`encode` necesita la señal entera de antemano, porque STREAMINFO lleva la
duración total y el MD5 del audio. Para una fuente en vivo, `StreamEncoder`
escribe ambos en cero —el "desconocido" de FLAC— y va emitiendo frames a medida
que llega el audio:

```ts
import { StreamEncoder, STREAM_INFO_OFFSET } from '@kryxjs/codecs-flac'

const enc = new StreamEncoder(2, { sampleRate: 48000, bitsPerSample: 16 })
const parts = []
for await (const block of pcmSource) parts.push(enc.feed(block))
parts.push(enc.finish())

const file = Buffer.concat(parts)
enc.streamInfo().copy(file, STREAM_INFO_OFFSET)  // si el destino permite seek
```

Esa última línea es opcional. Sin ella el archivo suena bien pero no declara
duración ni se puede verificar; con ella, `verify(file)` devuelve `true` y la
duración queda registrada. En este modo no se escribe SEEKTABLE: sus offsets
apuntan a frames que todavía no existen cuando sale la cabecera.

### Conformidad y robustez

Validado contra el **testbench oficial de decodificadores FLAC**
([ietf-wg-cellar/flac-test-files](https://github.com/ietf-wg-cellar/flac-test-files)):
los 64 archivos del subset decodifican y verifican contra el MD5 guardado en su
STREAMINFO — la comprobación de integridad del propio spec — y los 64 se
re-codifican sin pérdida con nuestro encoder. Todos los archivos malformados se
rechazan o se detectan; ninguno revienta.

```sh
./scripts/conformance.sh   # baja el corpus (~440 MB, CC0) y lo corre
```

Las dos cosas que antes figuraban acá como limitaciones ya están cerradas: los
streams sin cabecera (multicast, sin marcador `fLaC`) decodifican desde 0.5.0, y
los que cambian frecuencia, canales o profundidad a mitad de reproducción desde
0.6.0.

El decoder además está fuzz-testeado (`tests/robustness.rs`): nunca paniquea con
entrada aleatoria, truncada o con bits volteados — solo devuelve error.

```ts
import { verify, readMetadata } from '@kryxjs/codecs-flac'

verify(bytes)             // true / false / null (el stream no guarda MD5)
readMetadata(bytes).md5   // el digest guardado, en hex
```

### Rendimiento

Medido con `cargo bench` sobre 1 s de estéreo a 44.1 kHz. El encode bajó de
~215 ms a **~7 ms (~31×)** entre 0.3.0 y 0.3.2 — árbol de sumas para Rice +
parámetro analítico, estimación del orden LPC desde la curva de error de
Levinson, y autocorrelación auto-vectorizada — todo en Rust seguro y portable,
sin cambiar la salida. El decode usa lector de bits por chunks (~1.15 ms).

Lo que se midió y se descartó está en las entradas del changelog: un kernel AVX2
con dispatch en runtime para el residuo LPC salió *más lento* que el escalar en
los órdenes 8-12 que usa FLAC, y una variante portable con varios acumuladores
no ganó nada en SSE2. Los tiempos absolutos son de una máquina — corré
`cargo bench` para los tuyos.

Para el techo AVX en tu máquina, compila con codegen nativo:

```sh
RUSTFLAGS="-C target-cpu=native" npm run build
```

## Hoja de ruta

- **M1** — núcleo decodificador. _hecho_
- **M2** — bindings N-API + SDK TypeScript (`@kryxjs/codecs-flac`). _hecho_
- **M3** — verificación de CRC, metadatos (tags / carátula / seek table),
  decodificación por rango. _hecho_
- **M4** — codificador lossless (FIXED + LPC + decorrelación estéreo). _hecho_
- **M5** — rendimiento: kernels SIMD / Zig en los bucles calientes, medido vs libFLAC.
- **M6** — decodificación en streaming, WASM, fuzzing + el corpus oficial de FLAC.

Ver [ROADMAP.md](./ROADMAP.md). Parte del ecosistema Kryx · Apache-2.0
