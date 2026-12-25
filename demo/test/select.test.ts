import { Side } from 'tapetiles'
import { describe, expect, it } from 'vitest'
import {
  barAt,
  gapsIn,
  hasUnknownSide,
  priceExtent,
  quantile,
  totals,
  tradeAt,
  tradeDensity,
  visible,
} from '../src/data/select'
import { barsOf, randomFrom, tradesOf } from './data'

describe('what is in view', () => {
  const bars = barsOf(10, [
    [0, 1, 5, 3],
    [10, 2, 6, 4],
    [30, 3, 9, 5],
  ])

  it('includes a bar that started before the view and is still running', () => {
    expect(visible(bars, { from: 15, to: 40 })).toEqual({ start: 1, end: 3 })
    expect(visible(bars, { from: 20, to: 30 })).toEqual({ start: 2, end: 2 })
  })

  it('notices volume without a side in those bars only', () => {
    const mixed = { ...bars, volumeUnknown: Float64Array.of(0, 4, 0) }
    expect(hasUnknownSide(mixed, { from: 0, to: 40 })).toBe(true)
    expect(hasUnknownSide(mixed, { from: 20, to: 40 })).toBe(false)
  })

  it('finds the lowest and highest price of those bars only', () => {
    expect(priceExtent(bars, { from: 0, to: 20 })).toEqual({ low: 1, high: 6 })
    expect(priceExtent(bars, { from: 20, to: 30 })).toBeNull()
  })

  it('counts trades per pixel from the bars that hold them', () => {
    expect(tradeDensity(bars, { from: 0, to: 20 }, 100)).toBeCloseTo(0.07, 12)
  })

  it('adds up what a screen reader is told', () => {
    expect(totals(bars, { from: 0, to: 20 })).toEqual({
      open: 1,
      high: 6,
      low: 1,
      close: 6,
      volume: 7,
      trades: 7,
    })
    const trades = tradesOf([
      [1, 10, 2],
      [2, 14, 1],
      [2, 9, 4],
    ])
    expect(totals(trades, { from: 0, to: 3 })).toEqual({
      open: 10,
      high: 14,
      low: 9,
      close: 9,
      volume: 7,
      trades: 3,
    })
    expect(totals(trades, { from: 3, to: 9 })).toBeNull()
  })

  it('takes a quantile without reordering the column', () => {
    const values = Float64Array.of(5, 1, 100, 3)
    expect(quantile(values, 0.5)).toBe(5)
    expect(quantile(values, 1)).toBe(100)
    expect(quantile(new Float64Array(), 0.5)).toBe(0)
    expect([...values]).toEqual([5, 1, 100, 3])
  })

  it('returns gaps that touch the view', () => {
    const gap = { from: 10, to: 20, kind: 'halt' as const, note: null }
    expect(gapsIn([gap], { from: 19, to: 30 })).toEqual([gap])
    expect(gapsIn([gap], { from: 20, to: 30 })).toEqual([])
  })
})

describe('hit testing a bar', () => {
  const bars = barsOf(10, [
    [0, 1, 2],
    [10, 1, 2],
    [30, 1, 2],
  ])

  it('finds the bar whose time contains the pointer', () => {
    expect([0, 9.99, 10, 19, 30, 39].map((time) => barAt(bars, time))).toEqual([0, 0, 1, 1, 2, 2])
  })

  it('finds nothing where no trade happened', () => {
    expect([-1, 20, 29.9, 40].map((time) => barAt(bars, time))).toEqual([-1, -1, -1, -1])
    expect(barAt(barsOf(10, []), 5)).toBe(-1)
  })
})

describe('hit testing a trade', () => {
  const view = { from: 0, to: 1_000 }
  const on = { view, width: 500, yOf: (price: number) => 300 - price }

  it('agrees with measuring the distance to every trade', () => {
    const random = randomFrom(7)
    const rows = Array.from({ length: 400 }, () => random() * 1_000)
      .sort((a, b) => a - b)
      .map((time) => [time, random() * 300, 1, Side.Sell] as const)
    const trades = tradesOf(rows)
    for (let i = 0; i < 200; i++) {
      const point = { x: random() * 500, y: random() * 300 }
      const distances = rows.map(([time, price]) =>
        Math.hypot(time / 2 - point.x, 300 - price - point.y),
      )
      const nearest = Math.min(...distances)
      const found = tradeAt(trades, on, point, 12)
      if (nearest > 12) expect(found).toBe(-1)
      else expect(distances[found]).toBeCloseTo(nearest, 9)
    }
  })

  it('picks the last of several trades drawn on the same spot, which is the one on top', () => {
    const trades = tradesOf([
      [100, 50, 1],
      [100, 50, 2],
      [100, 50, 3],
    ])
    expect(tradeAt(trades, on, { x: 50, y: 250 }, 5)).toBe(2)
  })
})
