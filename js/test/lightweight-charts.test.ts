import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { positionAt, timeAt } from '../src/axis.js'
import type { Bars, BarsRequest, Market } from '../src/index.js'
import { type ConnectOptions, connect } from '../src/lightweight-charts.js'
import { FakeChart } from './support/chart.js'

const SECOND = 1000
const MINUTE = 60 * SECOND
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR
const STEPS = { '1m': MINUTE, '5m': 5 * MINUTE, '30m': 30 * MINUTE, '4h': 4 * HOUR, '1d': DAY }
const FIRST = Date.UTC(2024, 0, 1)
const LAST = Date.UTC(2024, 5, 1) - 1

const always = () => true
/** Trades only from 14:00 to 21:00 on weekdays, like a stock market. */
const officeHours = (time: number) => {
  const date = new Date(time)
  const weekday = date.getUTCDay() % 6 !== 0
  return weekday && date.getUTCHours() >= 14 && date.getUTCHours() < 21
}

/** A market that answers from a formula and records what it was asked. */
class FakeMarket {
  requests: (BarsRequest & { from: number; to: number })[] = []
  /** Holds back the answers until it settles. */
  hold: Promise<void> | null = null
  error: Error | null = null
  readonly info = { first: FIRST, last: LAST, end: LAST + 0.001, timeframes: Object.keys(STEPS) }

  constructor(private readonly isOpen: (time: number) => boolean) {}

  async bars(request: BarsRequest): Promise<Bars> {
    this.requests.push(request as (typeof this.requests)[number])
    if (this.hold) await this.hold
    request.signal?.throwIfAborted()
    if (this.error) throw this.error
    const step = STEPS[request.timeframe as keyof typeof STEPS]
    const time: number[] = []
    const start = Math.max(Math.floor(Number(request.from) / step) * step, FIRST)
    for (let at = start; at < Math.min(Number(request.to), LAST); at += step) {
      const parts = Math.max(step / (30 * MINUTE), 1)
      const open = Array.from({ length: parts }, (_, part) => at + part * 30 * MINUTE)
      if (open.some(this.isOpen)) time.push(at)
    }
    const column = (value: number) => new Float64Array(time.length).fill(value)
    return {
      kind: 'bars',
      timeframe: request.timeframe,
      step,
      time: Float64Array.from(time),
      open: column(2),
      high: column(4),
      low: column(1),
      close: column(3),
      volumeBuy: column(1),
      volumeSell: column(2),
      volumeUnknown: column(4),
      count: column(1),
    }
  }
}

let chart: FakeChart
let market: FakeMarket

beforeEach(() => {
  chart = new FakeChart()
  market = new FakeMarket(always)
  vi.stubGlobal('requestAnimationFrame', chart.requestFrame)
})
afterEach(() => vi.unstubAllGlobals())

function start(options: Partial<ConnectOptions> = {}): () => void {
  return connect(market as unknown as Market, { ...chart.options, ...options })
}

/** Runs frames and answers until nothing moves any more. */
async function settle(): Promise<void> {
  for (let quiet = 0, round = 0; quiet < 3; round++) {
    const before = market.requests.length + chart.draws
    await new Promise((resolve) => setImmediate(resolve))
    chart.frame()
    quiet = market.requests.length + chart.draws === before ? quiet + 1 : 0
    if (round > 50) throw new Error('The adapter keeps loading without any input')
  }
}

const range = (from: number, to: number) => ({ from: FIRST + from, to: FIRST + to })

describe('the axis', () => {
  const bars = { time: Float64Array.of(100, 110, 150, 160), step: 10 }

  test('leaves out the time between bars', () => {
    expect(timeAt(bars, 1.5)).toBe(115)
    expect(timeAt(bars, 2)).toBe(150)
    expect(positionAt(bars, 130)).toBe(2)
    expect(positionAt(bars, 155)).toBe(2.5)
  })

  test('goes on at the same pace outside the bars', () => {
    expect(timeAt(bars, -2)).toBe(80)
    expect(timeAt(bars, 5)).toBe(180)
    expect(positionAt(bars, 80)).toBe(-2)
    expect(positionAt(bars, 180)).toBe(5)
  })

  test('works in both directions', () => {
    for (const position of [-3.25, 0, 0.5, 1, 1.75, 3.5, 9]) {
      expect(positionAt(bars, timeAt(bars, position))).toBeCloseTo(position, 9)
    }
  })
})

describe('the first view', () => {
  test('shows the whole dataset, with times in seconds and total volume', async () => {
    start()
    await settle()
    // 152 days over 300 bars of 4 px is one day per bar.
    expect(chart.step).toBe(DAY / SECOND)
    expect(chart.data[0]).toEqual({ time: FIRST / SECOND, open: 2, high: 4, low: 1, close: 3 })
    expect(chart.volume[0]).toEqual({ time: FIRST / SECOND, value: 7 })
    expect(chart.edges[0]).toBeCloseTo(FIRST / SECOND, 3)
    expect(chart.edges[1]).toBeCloseTo(LAST / SECOND, 1)
    expect(chart.draws).toBe(1)
  })

  test('shows the range that was asked for, with bars to spare', async () => {
    start({ range: range(10 * DAY, 11 * DAY) })
    await settle()
    expect(chart.step).toBe((5 * MINUTE) / SECOND)
    expect(chart.edges[0]).toBeCloseTo((FIRST + 10 * DAY) / SECOND, 3)
    expect(chart.edges[1]).toBeCloseTo((FIRST + 11 * DAY) / SECOND, 3)
    expect(chart.data).toHaveLength(5 * 288)
  })

  test('uses wider bars on request', async () => {
    start({ range: range(10 * DAY, 11 * DAY), minBarWidth: 10 })
    await settle()
    expect(chart.step).toBe((30 * MINUTE) / SECOND)
  })

  test('a range without any trades shows the nearest bars', async () => {
    market = new FakeMarket(officeHours)
    // Saturday, 6 January 2024.
    start({ range: range(5 * DAY + HOUR, 5 * DAY + 2 * HOUR) })
    await settle()
    expect(chart.data.length).toBeGreaterThan(0)
  })

  test('works for a dataset with a single trade', async () => {
    market.info.first = LAST
    start()
    await settle()
    expect(chart.data.length).toBeGreaterThan(0)
  })

  test('refuses options that make no sense', () => {
    expect(() => start({ range: range(DAY, DAY) })).toThrow(RangeError)
    expect(() => start({ minBarWidth: 0 })).toThrow(RangeError)
    expect(chart.listening).toBe(false)
  })
})

describe('moving', () => {
  test('a drag loads more only when less than one view is left', async () => {
    start({ range: range(50 * DAY, 51 * DAY) })
    await settle()
    const [from] = chart.edges
    chart.press()
    chart.drag(600)
    chart.release()
    await settle()
    expect(chart.draws).toBe(1)
    expect(chart.edges[0]).toBeCloseTo(from - DAY / 2 / SECOND, 3)

    chart.press()
    chart.drag(900)
    chart.release()
    await settle()
    expect(chart.draws).toBe(2)
    expect(chart.edges[0]).toBeCloseTo(from - (1.25 * DAY) / SECOND, 3)
  })

  test('bars that arrive during a drag wait for its end', async () => {
    start({ range: range(50 * DAY, 51 * DAY) })
    await settle()
    const [from] = chart.edges
    chart.press()
    chart.drag(1300)
    await settle()
    expect(market.requests).toHaveLength(2)
    expect(chart.draws).toBe(1)
    chart.drag(1320)
    expect(chart.edges[0]).toBeCloseTo(from - (1.1 * DAY) / SECOND, 3)
    chart.release()
    await settle()
    expect(chart.draws).toBe(2)
    expect(chart.edges[0]).toBeCloseTo(from - (1.1 * DAY) / SECOND, 3)
  })

  test.each<[string, () => void]>([
    ['the browser takes the pointer over', () => chart.cancel()],
    ['the pointer is back without a pressed button', () => chart.move(0)],
    ['the window loses the focus', () => chart.blur()],
  ])('a drag also ends when %s', async (_, end) => {
    start({ range: range(50 * DAY, 51 * DAY) })
    await settle()
    chart.press()
    chart.drag(1300)
    const [from] = chart.edges
    chart.move(1)
    await settle()
    expect(chart.draws).toBe(1)
    end()
    await settle()
    expect(chart.draws).toBe(2)
    expect(chart.edges[0]).toBeCloseTo(from, 3)
  })

  test('zooming changes the level and keeps the edges in place', async () => {
    start({ range: range(50 * DAY, 51 * DAY) })
    await settle()
    chart.zoom(5, 0.25)
    const expected = chart.edges
    await settle()
    expect(chart.step).toBe(MINUTE / SECOND)
    expect(chart.edges[0]).toBeCloseTo(expected[0], 3)
    expect(chart.edges[1]).toBeCloseTo(expected[1], 3)
  })

  test('closing hours take no room and do not look like zooming out', async () => {
    market = new FakeMarket(officeHours)
    start({ range: range(4 * DAY + 14 * HOUR, 4 * DAY + 18 * HOUR) })
    await settle()
    expect(chart.step).toBe(MINUTE / SECOND)
    // From Friday into Monday.
    chart.press()
    chart.drag(-1000)
    chart.release()
    await settle()
    expect(chart.step).toBe(MINUTE / SECOND)
    const { from, to } = chart.range as { from: number; to: number }
    expect(from).toBeGreaterThan(to - from)
    expect(chart.data.length - to).toBeGreaterThan(to - from)
  })

  test.each([
    ['without a break', always],
    ['with closing hours', officeHours],
  ])('any mix of moves settles, keeps its place and leaves no hole, %s', async (_, isOpen) => {
    market = new FakeMarket(isOpen)
    start({ range: range(50 * DAY, 51 * DAY) })
    await settle()
    let state = 12_345
    const random = () => {
      state = (Math.imul(state, 1_664_525) + 1_013_904_223) >>> 0
      return state / 2 ** 32
    }
    for (let round = 0; round < 150; round++) {
      if (random() < 0.5) chart.zoom(0.4 + 1.6 * random(), random())
      else {
        chart.press()
        chart.drag(2400 * (random() - 0.5))
        chart.release()
      }
      const [from, to] = chart.edges
      const tolerance = (to - from) / 100
      await settle()
      expect(Math.abs(chart.edges[0] - from)).toBeLessThan(tolerance)
      expect(Math.abs(chart.edges[1] - to)).toBeLessThan(tolerance)

      if (chart.step * SECOND < DAY) expect(chart.barSpacing).toBeGreaterThan(3.9)

      // Empty space at a side is fine only where the dataset ends, give or take a weekend.
      const range = chart.range as { from: number; to: number }
      const start = (chart.data[0]?.time as number) * SECOND
      const end = (chart.data.at(-1)?.time as number) * SECOND
      if (range.from < 0) expect(start - FIRST).toBeLessThan(4 * DAY)
      if (range.to > chart.data.length - 1) expect(LAST - end).toBeLessThan(4 * DAY)
    }
  })
})

describe('loading', () => {
  test('a load that no longer fits the view is cancelled and never drawn', async () => {
    start({ range: range(50 * DAY, 51 * DAY) })
    await settle()
    let release = () => {}
    market.hold = new Promise((resolve) => {
      release = resolve
    })
    chart.zoom(5, 0.5)
    const [fine] = market.requests.slice(-1)
    chart.zoom(1 / 40, 0.5)
    expect(fine?.signal?.aborted).toBe(true)
    const [coarse] = market.requests.slice(-1)
    expect([fine?.timeframe, coarse?.timeframe]).toEqual(['1m', '4h'])
    release()
    await settle()
    expect(chart.draws).toBe(2)
    expect(chart.step).toBe((4 * HOUR) / SECOND)
  })

  test('small moves do not restart a load that still covers the view', async () => {
    start({ range: range(50 * DAY, 51 * DAY) })
    await settle()
    let release = () => {}
    market.hold = new Promise((resolve) => {
      release = resolve
    })
    for (let step = 0; step < 10; step++) chart.zoom(0.97, 0.5)
    chart.zoom(0.6, 0.5)
    const requests = market.requests.length
    for (let step = 0; step < 10; step++) chart.zoom(0.995, 0.5)
    expect(market.requests).toHaveLength(requests)
    release()
    await settle()
  })

  test('an error is reported, and the next move tries again', async () => {
    const onError = vi.fn()
    start({ range: range(50 * DAY, 51 * DAY), onError })
    await settle()
    market.error = new Error('offline')
    chart.zoom(5, 0.5)
    await settle()
    expect(onError.mock.calls).toEqual([[market.error]])
    market.error = null
    chart.zoom(1.01, 0.5)
    await settle()
    expect(onError).toHaveBeenCalledTimes(1)
    expect(chart.step).toBe(MINUTE / SECOND)
  })

  test('disconnecting cancels the load and stops listening', async () => {
    const onError = vi.fn()
    const disconnect = start({ range: range(50 * DAY, 51 * DAY), onError })
    await settle()
    chart.zoom(5, 0.5)
    disconnect()
    expect(market.requests.at(-1)?.signal?.aborted).toBe(true)
    expect(chart.listening).toBe(false)
    await settle()
    chart.press()
    chart.release()
    expect(chart.draws).toBe(1)
    expect(onError).not.toHaveBeenCalled()
  })

  test('a chart without a size waits', async () => {
    chart.width = 0
    start()
    await settle()
    expect(market.requests).toHaveLength(0)
  })
})
