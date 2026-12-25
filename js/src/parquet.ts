import { parquetMetadata, snappyUncompress } from 'hyparquet'
import { parquetHeader } from 'hyparquet/src/column.js'
import { deltaBinaryUnpack } from 'hyparquet/src/delta.js'
import { readVarInt } from 'hyparquet/src/thrift.js'
import { CorruptFileError } from './errors.js'
import { WORDS_128 } from './integers.js'
import type { DataFile } from './manifest.js'

/*
 * The layout fixes the encoding of every column, so this module decodes pages itself and
 * uses only the low-level parts of hyparquet. Its high-level reader is asynchronous, turns
 * times into `Date` and decimals into rounded numbers, and trusts the sizes a page claims.
 */

export interface Column {
  name: string
  kind: 'time' | 'decimal' | 'integer' | 'side' | 'notional'
  /** Decimals of a `decimal` or `notional` column. */
  decimals?: number
}

/** What the layout says about the files of a table. */
export interface FileLayout {
  /** Every column in the files. */
  columns: Column[]
  /** Whether each row has its own time. Trades and bins share them. */
  strict: boolean
  /** Rows in a full row group. */
  groupRows: number
}

/** Where one column of one row group is stored. */
export interface Chunk {
  start: number
  end: number
  codec: string
}

export interface RowGroup {
  rows: number
  /** Lowest and highest `ts`, in microseconds. */
  first: number
  last: number
  chunks: Chunk[]
}

interface Page {
  dictionary: boolean
  encoding: string
  rows: number
  body: Uint8Array
}

type SchemaElement = ReturnType<typeof parquetMetadata>['schema'][number]

const MAGIC_BYTES = 4
/** The footer length and the closing `PAR1`. */
const TRAILER_BYTES = 8
const NOTIONAL_BYTES = 16
const PHYSICAL_TYPES = {
  time: 'INT64',
  decimal: 'INT64',
  integer: 'INT64',
  side: 'INT32',
  notional: 'FIXED_LEN_BYTE_ARRAY',
} as const

/** Reads the row groups from a buffer that ends with the file's footer. */
export function readFooter(bytes: Uint8Array, file: DataFile, layout: FileLayout): RowGroup[] {
  const { columns } = layout
  try {
    const metadata = parquetMetadata(bytes, {
      geoparquet: false,
      // The default turns times into `Date`, which drops the microseconds.
      parsers: { timestampFromMicroseconds: (micros) => micros },
    })
    check(
      metadata.metadata_length + TRAILER_BYTES === file.footerBytes,
      'the footer size differs from the manifest',
    )
    checkSchema(metadata.schema, columns)

    const groups = metadata.row_groups.map((group, index): RowGroup => {
      const what = `row group ${index}`
      check(group.columns.length === columns.length, `${what} has missing columns`)
      const times = group.columns[0]?.meta_data?.statistics
      return {
        rows: toCount(group.num_rows, `${what}: rows`),
        first: toCount(times?.min_value ?? times?.min, `${what}: lowest ts`),
        last: toCount(times?.max_value ?? times?.max, `${what}: highest ts`),
        chunks: group.columns.map(({ meta_data: meta }, column) => {
          const name = `${what}, column ${columns[column]?.name}`
          check(meta !== undefined, `${name} has no metadata`)
          const start = toCount(meta?.dictionary_page_offset || meta?.data_page_offset, name)
          const end = start + toCount(meta?.total_compressed_size, name)
          return { start, end, codec: String(meta?.codec) }
        }),
      }
    })
    checkGroups(groups, file, layout)
    return groups
  } catch (cause) {
    throw corrupt(file, 'invalid Parquet footer', cause)
  }
}

export function decodeInt64(bytes: Uint8Array, codec: string, rows: number): BigInt64Array {
  const values = new BigInt64Array(rows)
  decodePages(bytes, codec, rows, ['DELTA_BINARY_PACKED'], ({ body, rows: count }, at) => {
    checkDeltaHeader(body, count)
    deltaBinaryUnpack({ view: viewOf(body), offset: 0 }, count, values.subarray(at, at + count))
  })
  return values
}

/** Decodes a dictionary column of small integers. */
export function decodeSide(bytes: Uint8Array, codec: string, rows: number): Uint8Array {
  const values = new Uint8Array(rows)
  const encodings = ['RLE_DICTIONARY', 'PLAIN_DICTIONARY']
  decodePages(bytes, codec, rows, encodings, ({ body, rows: count }, at, dictionary) => {
    check(dictionary !== null, 'the dictionary is missing')
    unpackIndexes(body, values.subarray(at, at + count))
    const sides = readSides(dictionary as Page)
    for (let row = at; row < at + count; row++) {
      const side = sides[values[row] as number]
      if (side === undefined) throw new Error(`row ${row} is not in the dictionary`)
      values[row] = side
    }
  })
  return values
}

/** Decodes 128-bit big-endian integers into 32-bit words, most significant first. */
export function decodeNotional(bytes: Uint8Array, codec: string, rows: number): Uint32Array {
  const words = new Uint32Array(rows * WORDS_128)
  decodePages(bytes, codec, rows, ['BYTE_STREAM_SPLIT'], ({ body, rows: count }, at) => {
    check(body.length === count * NOTIONAL_BYTES, 'a page has the wrong size')
    for (let byte = 0; byte < NOTIONAL_BYTES; byte++) {
      const stream = byte * count
      const shift = 24 - (byte % 4) * 8
      let word = at * WORDS_128 + (byte >> 2)
      for (let row = 0; row < count; row++) {
        words[word] = (words[word] as number) | ((body[stream + row] as number) << shift)
        word += WORDS_128
      }
    }
  })
  return words
}

/** Adds the file name to an error, and keeps errors that already carry one. */
export function corrupt(file: DataFile, reason: string, cause: unknown): CorruptFileError {
  if (cause instanceof CorruptFileError) return cause
  const detail = cause instanceof Error ? cause.message : String(cause)
  return new CorruptFileError(file.path, `${reason}: ${detail}`, { cause })
}

export function check(ok: boolean, message: string): void {
  if (!ok) throw new Error(message)
}

function checkSchema([root, ...elements]: SchemaElement[], columns: Column[]): void {
  const names = elements.map(({ name }) => name).join(', ')
  const expected = columns.map(({ name }) => name).join(', ')
  check(root?.num_children === columns.length && names === expected, `columns are ${names}`)
  elements.forEach((element, index) => {
    const column = columns[index] as Column
    const { type, repetition_type, type_length, logical_type: logical } = element
    const right =
      type === PHYSICAL_TYPES[column.kind] &&
      repetition_type === 'REQUIRED' &&
      (column.kind !== 'notional' || type_length === NOTIONAL_BYTES)
    check(right, `column ${column.name} has the wrong type`)
    if (column.kind === 'time') {
      const micros =
        element.converted_type === 'TIMESTAMP_MICROS' ||
        (logical?.type === 'TIMESTAMP' && logical.unit === 'MICROS')
      check(micros, `column ${column.name} is not in microseconds`)
    }
    if (column.decimals !== undefined) {
      const scale = element.scale ?? (logical?.type === 'DECIMAL' ? logical.scale : undefined)
      check(
        scale === column.decimals,
        `column ${column.name} has ${scale} decimals, but the manifest says ${column.decimals}`,
      )
    }
  })
}

function checkGroups(groups: RowGroup[], file: DataFile, { strict, groupRows }: FileLayout): void {
  const dataEnd = file.bytes - file.footerBytes
  let rows = 0
  let previous = Number.NEGATIVE_INFINITY
  groups.forEach((group, index) => {
    // Memory is reserved for this many rows before a single one is read.
    check(
      group.rows <= groupRows,
      `row group ${index} lists ${group.rows} rows, over the limit of ${groupRows}`,
    )
    const ordered = strict ? group.first > previous : group.first >= previous
    check(ordered && group.first <= group.last, `row group ${index} is not in time order`)
    let start = MAGIC_BYTES
    for (const chunk of group.chunks) {
      check(
        chunk.start >= start && chunk.end > chunk.start && chunk.end <= dataEnd,
        `row group ${index} points outside the data`,
      )
      start = chunk.end
    }
    previous = group.last
    rows += group.rows
  })
  check(rows === file.rows, `it lists ${rows} rows, but the manifest says ${file.rows}`)
  check(
    groups[0]?.first === file.first && groups.at(-1)?.last === file.last,
    'its period differs from the manifest',
  )
}

function decodePages(
  bytes: Uint8Array,
  codec: string,
  rows: number,
  encodings: string[],
  decode: (page: Page, at: number, dictionary: Page | null) => void,
): void {
  // Well above what any layout encoding needs. A damaged size must not reserve gigabytes.
  const maxBytes = rows * 24 + 65_536
  const reader = { view: viewOf(bytes), offset: 0 }
  let dictionary: Page | null = null
  let at = 0
  while (reader.offset < bytes.length) {
    const page = readPage(reader, bytes, codec, maxBytes)
    if (page.dictionary) {
      dictionary = page
      continue
    }
    check(encodings.includes(page.encoding), `encoding ${page.encoding} is not allowed`)
    check(page.rows > 0 && page.rows <= rows - at, 'a page has the wrong number of rows')
    decode(page, at, dictionary)
    at += page.rows
  }
  check(at === rows, `it holds ${at} rows instead of ${rows}`)
}

function readPage(
  reader: { view: DataView; offset: number },
  bytes: Uint8Array,
  codec: string,
  maxBytes: number,
): Page {
  const header = parquetHeader(reader)
  const { compressed_page_size: stored, uncompressed_page_size: size } = header
  const start = reader.offset
  reader.offset += stored
  check(stored >= 0 && reader.offset <= bytes.length, 'a page runs past the end of its column')
  check(size >= 0 && size <= maxBytes, `a page claims to hold ${size} bytes`)
  const body = bytes.subarray(start, reader.offset)

  const {
    dictionary_page_header: dictionary,
    data_page_header: v1,
    data_page_header_v2: v2,
  } = header
  if (v2) {
    // Required columns have no levels, so anything here means the header is damaged.
    const levels = v2.repetition_levels_byte_length + v2.definition_levels_byte_length
    check(levels === 0 && v2.num_nulls === 0, 'a page has null values')
  }
  const info = dictionary ?? v1 ?? v2
  if (!info) throw new Error(`page type ${header.type} is not allowed`)
  return {
    dictionary: dictionary !== undefined,
    encoding: info.encoding,
    rows: info.num_values,
    body: decompress(body, size, v2?.is_compressed === false ? 'UNCOMPRESSED' : codec),
  }
}

function decompress(body: Uint8Array, size: number, codec: string): Uint8Array {
  if (codec === 'UNCOMPRESSED') {
    check(body.length === size, 'a page has the wrong size')
    return body
  }
  check(codec === 'SNAPPY', `compression ${codec} is not allowed`)
  const output = new Uint8Array(size)
  snappyUncompress(body, output)
  return output
}

/** The decoder trusts these values, and a damaged one could make it reserve gigabytes. */
function checkDeltaHeader(body: Uint8Array, rows: number): void {
  const reader = { view: viewOf(body), offset: 0 }
  const blockSize = readVarInt(reader)
  const miniblocks = readVarInt(reader)
  const valid =
    blockSize > 0 && blockSize <= 65_536 && miniblocks > 0 && blockSize % (miniblocks * 32) === 0
  check(valid, 'a page has an invalid block size')
  check(readVarInt(reader) === rows, 'a page has the wrong number of values')
}

function readSides({ encoding, rows, body }: Page): Uint8Array {
  check(encoding === 'PLAIN' || encoding === 'PLAIN_DICTIONARY', 'the dictionary is not plain')
  check(rows > 0 && body.length === rows * 4, 'the dictionary has the wrong size')
  const view = viewOf(body)
  return Uint8Array.from({ length: rows }, (_, index) => {
    const side = view.getInt32(index * 4, true)
    check(side >= 0 && side <= 2, `side ${side} is not allowed`)
    return side
  })
}

/** Unpacks Parquet's mix of run-length and bit-packed runs, never writing past `output`. */
function unpackIndexes(body: Uint8Array, output: Uint8Array): void {
  const reader = { view: viewOf(body), offset: 1 }
  const width = body[0] ?? 0
  check(width <= 8, `dictionary indexes use ${width} bits`)
  const mask = (1 << width) - 1
  let at = 0
  while (at < output.length) {
    const header = readVarInt(reader)
    const left = output.length - at
    if (header & 1) {
      const groups = header >>> 1
      const start = reader.offset
      reader.offset += groups * width
      check(groups > 0 && reader.offset <= body.length, 'a dictionary run is cut short')
      const count = Math.min(groups * 8, left)
      for (let index = 0; index < count; index++) {
        const bit = index * width
        const byte = start + (bit >> 3)
        const pair = (body[byte] ?? 0) | ((body[byte + 1] ?? 0) << 8)
        output[at++] = (pair >> (bit & 7)) & mask
      }
    } else {
      const count = header >>> 1
      check(count > 0 && count <= left, 'a dictionary run has the wrong length')
      const value = width === 0 ? 0 : reader.view.getUint8(reader.offset++)
      output.fill(value, at, at + count)
      at += count
    }
  }
}

function toCount(value: unknown, what: string): number {
  const number = typeof value === 'bigint' ? Number(value) : Number.NaN
  check(Number.isSafeInteger(number) && number >= 0, `${what} is missing or out of range`)
  return number
}

function viewOf(bytes: Uint8Array): DataView {
  return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
}
