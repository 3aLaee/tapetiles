import { type Bars, type Footprint, Side, type Trades } from 'tapetiles'
import { at } from '../columns'

/**
 * Builds candles from trades already on screen. They match the stored bars, so candles can
 * fade out over the dots without another request and without a visible jump.
 */
export function barsFromTrades(trades: Trades, step: number): Bars {
  const { time, price, qty, side } = trades
  const size = countBars(time, step)
  const column = (): Float64Array => new Float64Array(size)
  const bars: Bars = {
    kind: 'bars',
    timeframe: '',
    step,
    time: column(),
    open: column(),
    high: column(),
    low: column(),
    close: column(),
    volumeBuy: column(),
    volumeSell: column(),
    volumeUnknown: column(),
    count: column(),
  }
  let bar = -1
  let start = Number.NaN
  for (let i = 0; i < time.length; i++) {
    const value = at(price, i)
    const begins = Math.floor(at(time, i) / step) * step
    if (begins !== start) {
      start = begins
      bar++
      bars.time[bar] = begins
      bars.open[bar] = value
      bars.high[bar] = value
      bars.low[bar] = value
    }
    if (value > at(bars.high, bar)) bars.high[bar] = value
    if (value < at(bars.low, bar)) bars.low[bar] = value
    bars.close[bar] = value
    bars.count[bar] = at(bars.count, bar) + 1
    const volume = volumeColumn(bars, at(side, i))
    volume[bar] = at(volume, bar) + at(qty, i)
  }
  return bars
}

function countBars(time: Float64Array, step: number): number {
  let count = 0
  let current = Number.NaN
  for (let i = 0; i < time.length; i++) {
    const begins = Math.floor(at(time, i) / step)
    if (begins !== current) {
      current = begins
      count++
    }
  }
  return count
}

function volumeColumn(bars: Bars, side: number): Float64Array {
  if (side === Side.Buy) return bars.volumeBuy
  return side === Side.Sell ? bars.volumeSell : bars.volumeUnknown
}

/** One row of volume at a price range inside one bar. */
export interface FootprintRow {
  readonly time: number
  /** Lower edge of the price range. */
  readonly price: number
  readonly buy: number
  readonly sell: number
  readonly unknown: number
}

/** Merges neighbouring price bins into rows of `factor` bins, aligned to zero. */
export function mergeBins(cells: Footprint, factor: number): FootprintRow[] {
  const rows: FootprintRow[] = []
  let row: { -readonly [K in keyof FootprintRow]: FootprintRow[K] } | null = null
  let key = Number.NaN
  for (let i = 0; i < cells.time.length; i++) {
    const time = at(cells.time, i)
    const rowKey = Math.floor(Math.round(at(cells.price, i) / cells.binSize) / factor)
    if (!row || row.time !== time || key !== rowKey) {
      row = { time, price: rowKey * factor * cells.binSize, buy: 0, sell: 0, unknown: 0 }
      key = rowKey
      rows.push(row)
    }
    row.buy += at(cells.volumeBuy, i)
    row.sell += at(cells.volumeSell, i)
    row.unknown += at(cells.volumeUnknown, i)
  }
  return rows
}
