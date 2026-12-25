import { Int64Column, WORDS_128 } from './integers.js'
import type { DataFile, Level, Manifest } from './manifest.js'
import {
  type Column,
  check,
  corrupt,
  decodeInt64,
  decodeNotional,
  decodeSide,
  type FileLayout,
  type RowGroup,
} from './parquet.js'

export interface TradeRows {
  ts: Int64Column
  price: Int64Column
  qty: Int64Column
  /** `Side` values. */
  side: Uint8Array
}

export interface Volumes {
  volumeBuy: Int64Column
  volumeSell: Int64Column
  volumeUnknown: Int64Column
  count: Int64Column
}

export interface BarRows extends Volumes {
  ts: Int64Column
  open: Int64Column
  high: Int64Column
  low: Int64Column
  close: Int64Column
}

export interface BinRows extends Volumes {
  ts: Int64Column
  price: Int64Column
}

/** The columns of a set of files that are always loaded together. */
export interface Table<T> extends FileLayout {
  files: DataFile[]
  /** Loaded columns, as a half-open range of positions in `columns`. */
  from: number
  to: number
  /** Memory taken by one decoded row. */
  bytesPerRow: number
  decode(columns: ColumnReader, group: RowGroup): T
}

type ColumnReader = {
  int64(name: string, min?: 0 | 1): Int64Column
  side(name: string): Uint8Array
  notional(name: string): Uint32Array
}

const TIME: Column = { name: 'ts', kind: 'time' }
const TRADE_GROUP_ROWS = 16_384
const BAR_GROUP_ROWS = 4_096
const BIN_GROUP_ROWS = 8_192

export function tradeTable({ trades, priceDecimals, qtyDecimals }: Manifest): Table<TradeRows> {
  const columns: Column[] = [
    TIME,
    { name: 'price', kind: 'decimal', decimals: priceDecimals },
    { name: 'qty', kind: 'decimal', decimals: qtyDecimals },
    { name: 'side', kind: 'side' },
  ]
  const to = columns.length
  if (trades.hasIds) columns.push({ name: 'id', kind: 'integer' })
  return {
    files: trades.files,
    columns,
    strict: false,
    groupRows: TRADE_GROUP_ROWS,
    from: 0,
    to,
    bytesPerRow: 25,
    decode: (read, group) => ({
      ts: checkTimes(read.int64('ts'), group, 1, false),
      price: read.int64('price', 1),
      qty: read.int64('qty', 0),
      side: read.side('side'),
    }),
  }
}

export function barTable(manifest: Manifest, { files, step }: Level): Table<BarRows> {
  const columns = barColumns(manifest)
  return {
    files,
    columns,
    strict: true,
    groupRows: BAR_GROUP_ROWS,
    from: 0,
    to: columns.length - 1,
    bytesPerRow: 72,
    decode: (read, group) => {
      const rows = {
        ts: checkTimes(read.int64('ts'), group, step, true),
        open: read.int64('open', 1),
        high: read.int64('high', 1),
        low: read.int64('low', 1),
        close: read.int64('close', 1),
        ...readVolumes(read),
      }
      checkPrices(rows)
      return rows
    },
  }
}

/** Totals of price times quantity. They are large and rarely needed, so they load separately. */
export function notionalTable(manifest: Manifest, { files }: Level): Table<Uint32Array> {
  const columns = barColumns(manifest)
  return {
    files,
    columns,
    strict: true,
    groupRows: BAR_GROUP_ROWS,
    from: columns.length - 1,
    to: columns.length,
    bytesPerRow: WORDS_128 * 4,
    decode: (read) => read.notional('notional'),
  }
}

export function binTable(manifest: Manifest, bins: NonNullable<Manifest['bins']>): Table<BinRows> {
  const columns = [
    TIME,
    { name: 'price', kind: 'decimal', decimals: manifest.priceDecimals } as const,
    ...volumeColumns(manifest),
  ]
  return {
    files: bins.files,
    columns,
    strict: false,
    groupRows: BIN_GROUP_ROWS,
    from: 0,
    to: columns.length,
    bytesPerRow: 48,
    decode: (read, group) => ({
      ts: checkTimes(read.int64('ts'), group, bins.step, false),
      price: read.int64('price', 0),
      ...readVolumes(read),
    }),
  }
}

/** Decodes and checks one row group. `bytes` starts at the first loaded column. */
export function decodeRows<T>(
  table: Table<T>,
  file: DataFile,
  group: RowGroup,
  index: number,
  bytes: Uint8Array,
): T {
  const start = group.chunks[table.from]?.start as number
  const read = <C>(name: string, decode: (bytes: Uint8Array, codec: string, rows: number) => C) => {
    const chunk = group.chunks[table.columns.findIndex((column) => column.name === name)]
    try {
      if (!chunk) throw new Error('it does not exist')
      return decode(bytes.subarray(chunk.start - start, chunk.end - start), chunk.codec, group.rows)
    } catch (cause) {
      throw corrupt(file, `row group ${index}, column ${name}`, cause)
    }
  }
  try {
    return table.decode(
      {
        int64: (name, min) =>
          read(name, (...chunk) => checkMin(new Int64Column(decodeInt64(...chunk)), min)),
        side: (name) => read(name, decodeSide),
        notional: (name) => read(name, (...chunk) => checkNotional(decodeNotional(...chunk))),
      },
      group,
    )
  } catch (cause) {
    throw corrupt(file, `row group ${index}`, cause)
  }
}

function barColumns(manifest: Manifest): Column[] {
  const { priceDecimals, qtyDecimals } = manifest
  const prices = ['open', 'high', 'low', 'close']
  return [
    TIME,
    ...prices.map((name): Column => ({ name, kind: 'decimal', decimals: priceDecimals })),
    ...volumeColumns(manifest),
    { name: 'notional', kind: 'notional', decimals: priceDecimals + qtyDecimals },
  ]
}

function volumeColumns({ qtyDecimals }: Manifest): Column[] {
  const volumes = ['volume_buy', 'volume_sell', 'volume_unknown']
  return [
    ...volumes.map((name): Column => ({ name, kind: 'decimal', decimals: qtyDecimals })),
    { name: 'count', kind: 'integer' },
  ]
}

function readVolumes(read: ColumnReader): Volumes {
  return {
    volumeBuy: read.int64('volume_buy', 0),
    volumeSell: read.int64('volume_sell', 0),
    volumeUnknown: read.int64('volume_unknown', 0),
    count: read.int64('count', 1),
  }
}

function checkTimes(ts: Int64Column, group: RowGroup, step: number, strict: boolean): Int64Column {
  let previous = strict ? group.first - 1 : group.first
  for (let row = 0; row < ts.length; row++) {
    const time = ts.number(row)
    if (strict ? time <= previous : time < previous) {
      throw new Error(`row ${row}: ts ${time} is not in order`)
    }
    if (time % step !== 0) throw new Error(`row ${row}: ts ${time} is not the start of a bar`)
    previous = time
  }
  const matches = ts.number(0) === group.first && previous === group.last
  check(matches, 'ts differs from the statistics in the footer')
  return ts
}

function checkMin(column: Int64Column, min: 0 | 1 | undefined): Int64Column {
  if (min === undefined) return column
  for (let row = 0; row < column.length; row++) {
    const value = column.number(row)
    if (value < min) throw new Error(`row ${row}: ${value} is less than ${min}`)
  }
  return column
}

function checkNotional(words: Uint32Array): Uint32Array {
  for (let word = 0; word < words.length; word += WORDS_128) {
    if ((words[word] as number) >= 2 ** 31) {
      throw new Error(`row ${word / WORDS_128}: the value is negative`)
    }
  }
  return words
}

function checkPrices({ open, high, low, close }: BarRows): void {
  for (let row = 0; row < open.length; row++) {
    const inside =
      low.compare(row, open, row) <= 0 &&
      low.compare(row, close, row) <= 0 &&
      high.compare(row, open, row) >= 0 &&
      high.compare(row, close, row) >= 0
    if (!inside) throw new Error(`row ${row}: open or close is outside low to high`)
  }
}
