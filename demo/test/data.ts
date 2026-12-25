import { type Bars, type Footprint, Side, type Trades } from 'tapetiles'

/** Columns written as rows, which are easier to read in a test. */
export type TradeRow = readonly [time: number, price: number, qty: number, side?: number]

export function tradesOf(rows: readonly TradeRow[]): Trades {
  return {
    kind: 'trades',
    time: Float64Array.from(rows, (row) => row[0]),
    price: Float64Array.from(rows, (row) => row[1]),
    qty: Float64Array.from(rows, (row) => row[2]),
    side: Uint8Array.from(rows, (row) => row[3] ?? Side.Buy),
  }
}

export type BarRow = readonly [time: number, low: number, high: number, count?: number]

export function barsOf(step: number, rows: readonly BarRow[]): Bars {
  const column = (value: (row: BarRow) => number): Float64Array => Float64Array.from(rows, value)
  return {
    kind: 'bars',
    timeframe: `${step}ms`,
    step,
    time: column((row) => row[0]),
    open: column((row) => row[1]),
    high: column((row) => row[2]),
    low: column((row) => row[1]),
    close: column((row) => row[2]),
    volumeBuy: column(() => 2),
    volumeSell: column(() => 1),
    volumeUnknown: column(() => 0.5),
    count: column((row) => row[3] ?? 1),
  }
}

export type CellRow = readonly [time: number, price: number]

export function cellsOf(step: number, rows: readonly CellRow[]): Footprint {
  const column = (value: (row: CellRow) => number): Float64Array => Float64Array.from(rows, value)
  return {
    kind: 'footprint',
    timeframe: `${step}ms`,
    step,
    binSize: 0.5,
    time: column((row) => row[0]),
    price: column((row) => row[1]),
    volumeBuy: column(() => 2),
    volumeSell: column(() => 1),
    volumeUnknown: column(() => 0.5),
    count: column(() => 3),
  }
}

/** Repeatable numbers from 0 up to 1, so a failing test fails the same way every time. */
export function randomFrom(seed: number): () => number {
  let state = seed
  return () => {
    state = (Math.imul(state, 1_664_525) + 1_013_904_223) >>> 0
    return state / 2 ** 32
  }
}
