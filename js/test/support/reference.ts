import { type FileMetaData, parquetMetadata, parquetReadObjects } from 'hyparquet'
import { expect } from 'vitest'
import type { Bars, Footprint, Trades } from '../../src/index.js'
import { fixtureManifest, readFixture } from './server.js'

/*
 * The plainest possible calculation of every answer, straight from the fixture's trades and
 * with BigInt throughout. It shares no code with the library.
 */

export interface Trade {
  ts: bigint
  price: bigint
  qty: bigint
  side: number
}

export const PRICE_DECIMALS = 2
export const QTY_DECIMALS = 6
export const BIN_SIZE = 50n
export const UNITS: Record<string, bigint> = {
  s: 1_000_000n,
  m: 60_000_000n,
  h: 3_600_000_000n,
  d: 86_400_000_000n,
}

export async function readTrades(): Promise<Trade[]> {
  const trades: Trade[] = []
  for (const { path } of fixtureManifest().trades.files) {
    const bytes = Uint8Array.from(readFixture(path)).buffer
    const metadata: FileMetaData = parquetMetadata(bytes)
    // Without annotations hyparquet returns the stored integers.
    for (const element of metadata.schema) {
      delete element.converted_type
      delete element.logical_type
    }
    trades.push(...((await parquetReadObjects({ file: bytes, metadata })) as unknown as Trade[]))
  }
  return trades
}

export function stepOf(timeframe: string): bigint {
  return BigInt(timeframe.slice(0, -1)) * (UNITS[timeframe.slice(-1)] as bigint)
}

/** Nearest double of `value / 10^decimals`, through the decimal text. */
export function decimal(value: bigint, decimals: number): number {
  const digits = `${value < 0n ? -value : value}`.padStart(decimals + 1, '0')
  const split = digits.length - decimals
  return Number(`${value < 0n ? '-' : ''}${digits.slice(0, split)}.${digits.slice(split)}0`)
}

export function tradesIn(trades: Trade[], from: bigint, to: bigint): Record<string, number[]> {
  const rows = trades.filter(({ ts }) => ts >= from && ts < to)
  return {
    time: rows.map(({ ts }) => decimal(ts, 3)),
    price: rows.map(({ price }) => decimal(price, PRICE_DECIMALS)),
    qty: rows.map(({ qty }) => decimal(qty, QTY_DECIMALS)),
    side: rows.map(({ side }) => side),
  }
}

/** Every bar that starts in the range, and the one that is running at `from`. */
export function barsIn(trades: Trade[], timeframe: string, from: bigint, to: bigint) {
  const step = stepOf(timeframe)
  const groups = groupBy(trades, ({ ts }) => (ts / step) * step)
  const bars = [...groups].filter(([start]) => start + step > from && start < to && from < to)
  const sum = (rows: Trade[], side: number) =>
    rows.filter((row) => row.side === side).reduce((total, { qty }) => total + qty, 0n)
  const price = (pick: (rows: Trade[]) => Trade | undefined) =>
    bars.map(([, rows]) => decimal((pick(rows) as Trade).price, PRICE_DECIMALS))
  const volume = (side: number) => bars.map(([, rows]) => decimal(sum(rows, side), QTY_DECIMALS))
  return {
    time: bars.map(([start]) => decimal(start, 3)),
    open: price((rows) => rows[0]),
    high: price((rows) => rows.reduce((top, row) => (row.price > top.price ? row : top))),
    low: price((rows) => rows.reduce((top, row) => (row.price < top.price ? row : top))),
    close: price((rows) => rows.at(-1)),
    volumeUnknown: volume(0),
    volumeBuy: volume(1),
    volumeSell: volume(2),
    count: bars.map(([, rows]) => rows.length),
    notional: bars.map(([, rows]) =>
      decimal(
        rows.reduce((total, row) => total + row.price * row.qty, 0n),
        PRICE_DECIMALS + QTY_DECIMALS,
      ),
    ),
  }
}

export function footprintIn(trades: Trade[], timeframe: string, from: bigint, to: bigint) {
  const step = stepOf(timeframe)
  const cells = [...groupBy(trades, ({ ts }) => (ts / step) * step)]
    .filter(([start]) => start + step > from && start < to && from < to)
    .flatMap(([start, rows]) =>
      [...groupBy(rows, ({ price }) => (price / BIN_SIZE) * BIN_SIZE)]
        .sort(([a], [b]) => (a < b ? -1 : 1))
        .map(([price, members]) => ({ start, price, members })),
    )
  const volume = (side: number) =>
    cells.map(({ members }) =>
      decimal(
        members.filter((row) => row.side === side).reduce((total, { qty }) => total + qty, 0n),
        QTY_DECIMALS,
      ),
    )
  return {
    time: cells.map(({ start }) => decimal(start, 3)),
    price: cells.map(({ price }) => decimal(price, PRICE_DECIMALS)),
    volumeUnknown: volume(0),
    volumeBuy: volume(1),
    volumeSell: volume(2),
    count: cells.map(({ members }) => members.length),
  }
}

/** Compares every value bit for bit and names the first difference. */
export function expectColumns(
  actual: Bars | Trades | Footprint,
  expected: Record<string, number[]>,
): void {
  const columns = Object.entries(actual).filter(([, value]) => typeof value === 'object')
  expect(columns.map(([name]) => name).sort()).toEqual(Object.keys(expected).sort())
  for (const [name, column] of columns as [string, Float64Array][]) {
    const wanted = expected[name] as number[]
    expect(column.length, `${name} length`).toBe(wanted.length)
    const at = wanted.findIndex((value, index) => !Object.is(value, column[index]))
    if (at >= 0) expect(column[at], `${name}[${at}]`).toBe(wanted[at])
  }
}

function groupBy<T>(rows: T[], keyOf: (row: T) => bigint): Map<bigint, T[]> {
  const groups = new Map<bigint, T[]>()
  for (const row of rows) {
    const key = keyOf(row)
    const group = groups.get(key)
    if (group) group.push(row)
    else groups.set(key, [row])
  }
  return groups
}
