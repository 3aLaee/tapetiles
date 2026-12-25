import { describe, expect, it } from 'vitest'
import {
  binsPerRow,
  candleStep,
  dotRadius,
  dotScale,
  dotShare,
  footprintFit,
  readerWidth,
  roundDown,
  tradeBudget,
} from '../src/view/crossover'

const MINUTE = 60_000

describe('from candles to trades', () => {
  it('shows only candles where trades are dense and only dots where they are sparse', () => {
    expect(dotShare(5)).toBe(0)
    expect(dotShare(400)).toBe(0)
    expect(dotShare(0.6)).toBe(1)
    expect(dotShare(0.01)).toBe(1)
    expect(dotShare(0)).toBe(1)
  })

  it('changes over without a jump or a turn back', () => {
    let previous = 0
    for (let density = 6; density > 0.4; density /= 1.01) {
      const share = dotShare(density)
      expect(share).toBeGreaterThanOrEqual(previous)
      expect(share - previous).toBeLessThan(0.02)
      previous = share
    }
    expect(previous).toBe(1)
  })

  it('has the trades ready before the first dot appears', () => {
    // Dots start at 5 trades a pixel, so a screen of them has to fit into the request.
    for (const width of [300, 800, 1_600, 2_000]) {
      expect(tradeBudget(width)).toBeGreaterThanOrEqual(width * 5)
    }
    expect(tradeBudget(100)).toBe(1_000)
    expect(tradeBudget(9_000)).toBe(10_000)
  })
})

describe('dots', () => {
  it('gives twice the area to twice the quantity', () => {
    const area = (quantity: number): number => dotRadius(quantity, 100, 8) ** 2
    expect(area(80) / area(40)).toBeCloseTo(2, 9)
  })

  it('keeps tiny trades visible and huge ones in bounds', () => {
    expect(dotRadius(1e-9, 100, 8)).toBeGreaterThan(1)
    expect(dotRadius(1e9, 100, 8)).toBeLessThanOrEqual(18)
    expect(dotRadius(5, 0, 8)).toBeGreaterThan(1)
  })

  it('grows as trades spread out, within limits', () => {
    expect(dotScale(0.1)).toBeGreaterThan(dotScale(1))
    expect(dotScale(0)).toBeLessThanOrEqual(8)
    expect(dotScale(1_000)).toBe(3)
  })

  it('rounds the size shown in the key down to 1, 2 or 5', () => {
    expect(
      [0.37, 1, 4.9, 5, 87, 230].map(roundDown).map((value) => Number(value.toPrecision(3))),
    ).toEqual([0.2, 1, 2, 5, 50, 200])
    expect(roundDown(0)).toBe(0)
  })
})

describe('candles', () => {
  it('uses the shortest candle that is at least four pixels wide', () => {
    expect(candleStep(MINUTE / 4)).toBe(MINUTE)
    expect(candleStep(MINUTE / 4 + 1)).toBe(5 * MINUTE)
    expect(candleStep(1e9)).toBe(86_400_000)
  })

  it('asks the reader for a width at which two bars a pixel become four pixels a bar', () => {
    const width = 1_200
    const bars = readerWidth(width) * 2
    expect(width / bars).toBe(4)
    expect(readerWidth(0)).toBe(1)
  })
})

describe('volume by price', () => {
  it('fits when a bar is between 84 and 420 pixels wide', () => {
    expect(footprintFit(MINUTE / 85)).toEqual({ kind: 'fits', timeframe: '1m' })
    expect(footprintFit(MINUTE / 419)).toEqual({ kind: 'fits', timeframe: '1m' })
    expect(footprintFit(MINUTE / 83)).toEqual({ kind: 'fits', timeframe: '2m' })
    expect(footprintFit(MINUTE / 421)).toEqual({ kind: 'zoom-out' })
    expect(footprintFit((24 * 60 * MINUTE) / 85)).toEqual({ kind: 'fits', timeframe: '1d' })
    expect(footprintFit((24 * 60 * MINUTE) / 83)).toEqual({ kind: 'zoom-in' })
  })

  it('merges just enough price bins for a readable row', () => {
    expect(binsPerRow(14, 14)).toBe(1)
    expect(binsPerRow(7, 14)).toBe(2)
    expect(binsPerRow(6, 14)).toBe(5)
    expect(binsPerRow(0.1, 14)).toBe(200)
    expect(binsPerRow(0, 14)).toBe(1)
    for (let height = 0.003; height < 20; height *= 1.3) {
      expect(binsPerRow(height, 14) * height).toBeGreaterThanOrEqual(14 - 1e-9)
    }
  })
})
