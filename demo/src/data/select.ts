import type { Bars, Gap, Trades } from 'tapetiles'
import { at, lowerBound } from '../columns'
import { type Interval, overlaps, spanOf } from '../view/transform'

/** Positions `[start, end)` within columns. */
export interface Slice {
  readonly start: number
  readonly end: number
}

/** Items at least partly inside the view: a bar that started earlier still counts. */
export function visible(data: Bars | Trades, view: Interval): Slice {
  const start = lowerBound(data.time, view.from)
  const end = lowerBound(data.time, view.to)
  const previous = start - 1
  const reachesIn =
    data.kind === 'bars' && previous >= 0 && at(data.time, previous) + data.step > view.from
  return { start: reachesIn ? previous : start, end }
}

export interface Extent {
  readonly low: number
  readonly high: number
}

/** Lowest and highest price in view, or null when nothing is. */
export function priceExtent(data: Bars | Trades, view: Interval): Extent | null {
  const { start, end } = visible(data, view)
  const lows = data.kind === 'bars' ? data.low : data.price
  const highs = data.kind === 'bars' ? data.high : data.price
  let low = Number.POSITIVE_INFINITY
  let high = Number.NEGATIVE_INFINITY
  for (let i = start; i < end; i++) {
    if (at(lows, i) < low) low = at(lows, i)
    if (at(highs, i) > high) high = at(highs, i)
  }
  return low <= high ? { low, high } : null
}

export function joinExtents(a: Extent | null, b: Extent | null): Extent | null {
  if (!a || !b) return a ?? b
  return { low: Math.min(a.low, b.low), high: Math.max(a.high, b.high) }
}

export function largestVolume(bars: Bars, view: Interval): number {
  const { start, end } = visible(bars, view)
  let largest = 0
  for (let i = start; i < end; i++) largest = Math.max(largest, volumeAt(bars, i))
  return largest
}

export function volumeAt(bars: Bars, index: number): number {
  return at(bars.volumeBuy, index) + at(bars.volumeSell, index) + at(bars.volumeUnknown, index)
}

/** Trades per pixel across the view, counting what is really there. */
export function tradeDensity(data: Bars | Trades, view: Interval, width: number): number {
  const { start, end } = visible(data, view)
  if (data.kind === 'trades') return (end - start) / width
  let count = 0
  for (let i = start; i < end; i++) count += at(data.count, i)
  return count / width
}

/** A high quantile rather than the maximum, so one huge trade does not shrink all the others. */
export function quantile(values: Float64Array, share: number): number {
  if (values.length === 0) return 0
  const sorted = values.slice().sort()
  return at(sorted, Math.min(Math.floor(sorted.length * share), sorted.length - 1))
}

/** The bar that contains `time`, or -1. */
export function barAt(bars: Bars, time: number): number {
  const after = lowerBound(bars.time, time)
  if (after < bars.time.length && at(bars.time, after) === time) return after
  const index = after - 1
  return index >= 0 && time < at(bars.time, index) + bars.step ? index : -1
}

export interface Point {
  readonly x: number
  readonly y: number
}

/** Places trades on screen for hit testing. */
export interface Projection {
  readonly view: Interval
  readonly width: number
  yOf(price: number): number
}

/** The trade drawn closest to a point, or -1 when none is within `reach` pixels. */
export function tradeAt(trades: Trades, on: Projection, point: Point, reach: number): number {
  const perPixel = spanOf(on.view) / on.width
  const time = on.view.from + point.x * perPixel
  const start = lowerBound(trades.time, time - reach * perPixel)
  let nearest = -1
  let shortest = reach
  for (let i = start; i < trades.time.length; i++) {
    const dx = (at(trades.time, i) - time) / perPixel
    if (dx > reach) break
    const distance = Math.hypot(dx, on.yOf(at(trades.price, i)) - point.y)
    if (distance <= shortest) {
      shortest = distance
      nearest = i
    }
  }
  return nearest
}

export function hasUnknownSide(bars: Bars, view: Interval): boolean {
  const { start, end } = visible(bars, view)
  return bars.volumeUnknown.subarray(start, end).some((volume) => volume > 0)
}

/** What a view contains, for the text description. */
export interface Totals {
  readonly open: number
  readonly high: number
  readonly low: number
  readonly close: number
  readonly volume: number
  readonly trades: number
}

export function totals(data: Bars | Trades, view: Interval): Totals | null {
  const { start, end } = visible(data, view)
  const extent = priceExtent(data, view)
  if (!extent) return null
  let volume = 0
  let trades = 0
  for (let i = start; i < end; i++) {
    volume += data.kind === 'bars' ? volumeAt(data, i) : at(data.qty, i)
    trades += data.kind === 'bars' ? at(data.count, i) : 1
  }
  const [opens, closes] = data.kind === 'bars' ? [data.open, data.close] : [data.price, data.price]
  return { ...extent, open: at(opens, start), close: at(closes, end - 1), volume, trades }
}

export function gapsIn(gaps: readonly Gap[], view: Interval): Gap[] {
  return gaps.filter((gap) => overlaps(gap, view))
}
