import type { Bars, Trades } from 'tapetiles'
import { beforeEach, describe, expect, it } from 'vitest'
import { Compositor, type Inputs, type Scene } from '../src/render/compositor'
import { priceScale } from '../src/view/ticks'
import { barsOf, tradesOf } from './data'

const HOUR = 3_600_000
const everything = { from: 0, to: 100 * HOUR }
const busy = { from: 0, to: 10 * HOUR }
const empty = { from: 50 * HOUR, to: 60 * HOUR }

const bars = barsOf(HOUR, [
  [0, 10, 20],
  [HOUR, 15, 30],
])
const trades = tradesOf([
  [0, 10, 5],
  [HOUR, 30, 7],
])

describe('Compositor', () => {
  let compositor: Compositor

  beforeEach(() => {
    compositor = new Compositor()
  })

  const frame = (data: Bars | Trades | null, change: Partial<Inputs> = {}): Scene =>
    compositor.compose({
      view: busy,
      width: 1_000,
      main: data && { data, cells: null, range: everything, plan: null },
      under: null,
      final: true,
      elapsed: 16,
      priceStep: 0.01,
      ...change,
    })

  /** Draws until nothing moves any more, for at most two seconds. */
  const rest = (data: Bars | Trades | null, change: Partial<Inputs> = {}): Scene => {
    let scene = frame(data, change)
    for (let count = 0; scene.settling && count < 125; count++) scene = frame(data, change)
    return scene
  }

  it.each([
    ['candles', bars],
    ['single trades', trades],
    ['nothing at all', null],
  ])('comes to rest on %s', (_, data) => {
    expect(rest(data).settling).toBe(false)
  })

  it.each([
    ['candles', bars],
    ['single trades', trades],
  ])('comes to rest where %s have a hole, and keeps the last scales', (_, data) => {
    const before = rest(data)
    const after = rest(data, { view: empty })
    expect(after.settling).toBe(false)
    expect(after.volumePeak).toBe(before.volumePeak)
    expect(after.prices).toEqual(before.prices)
  })

  it('knows no prices before the first data arrives', () => {
    expect(frame(null).prices).toBeNull()
  })

  it.each([
    [0.9, 18],
    [60_000, 12],
    [100, 2],
    [0, 18],
  ])('centres a price that stays at %d, with %d decimals', (price, decimals) => {
    const flat = tradesOf([
      [0, price, 5],
      [HOUR, price, 7],
    ])
    const { prices, settling } = rest(flat, { priceStep: 10 ** -decimals })
    expect(settling).toBe(false)
    const { low, high } = prices ?? { low: 0, high: 0 }
    // Halfway up a plot of 400 pixels, to within one pixel.
    expect(Math.abs(((price - low) / (high - low)) * 400 - 200)).toBeLessThan(1)
    const { ticks } = priceScale(low, high, 400, 44, decimals)
    expect(ticks.length).toBeGreaterThanOrEqual(3)
    expect(ticks).toContain(price)
  })

  it('still shows a move of one step in an ordinary market', () => {
    const { prices } = rest(
      tradesOf([
        [0, 60_000, 5],
        [HOUR, 60_000.01, 7],
      ]),
    )
    expect(0.01 / ((prices?.high ?? 0) - (prices?.low ?? 0))).toBeCloseTo(0.2, 2)
  })

  it('fades between levels of detail, and leaves the old one behind', () => {
    rest(bars)
    const during = frame(barsOf(HOUR / 2, [[0, 10, 20]]))
    expect(during.previous?.candles).toBe(bars)
    expect(during.settling).toBe(true)
    expect(rest(barsOf(HOUR / 2, [[0, 10, 20]])).previous).toBeNull()
  })

  it('jumps straight to the end for visitors who prefer less motion', () => {
    rest(bars)
    const scene = frame(barsOf(HOUR / 2, [[0, 500, 900]]), { elapsed: null })
    expect(scene.settling).toBe(false)
    expect(scene.prices?.low).toBeLessThan(500)
    expect(scene.prices?.high).toBeGreaterThan(900)
  })
})
