import type {
  Bars,
  BarsRequest,
  Footprint,
  FootprintRequest,
  Market,
  MarketInfo,
  Trades,
  ViewRequest,
} from 'tapetiles'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { Loader, planFor, suits, type Target } from '../src/data/loader'
import { barsOf, cellsOf, tradesOf } from './data'

const HOUR = 3_600_000
const START = Date.UTC(2024, 0, 10)

const target = (from: number, hours: number, footprint: string | null = null): Target => ({
  view: { from: START + from * HOUR, to: START + (from + hours) * HOUR },
  width: 1_000,
  footprint,
})

interface Call {
  readonly request: ViewRequest
  answer(data: Bars | Trades): Promise<void>
  fail(error: Error): Promise<void>
}

/** A market whose answers the test hands out by itself, in any order. */
class ManualMarket implements Market {
  readonly info = {} as MarketInfo
  readonly stats = { requests: 0, bytes: 0, cacheHits: 0 }
  readonly calls: Call[] = []
  readonly prefetched: ViewRequest[] = []
  readonly footprints: FootprintRequest[] = []
  memory: Bars | Trades | null = null
  hasBins = true

  view(request: ViewRequest): Promise<Bars | Trades> {
    return new Promise((resolve, reject) => {
      const settle = async (act: () => void): Promise<void> => {
        act()
        await vi.advanceTimersByTimeAsync(0)
      }
      request.signal?.addEventListener('abort', () => reject(request.signal?.reason))
      this.calls.push({
        request,
        answer: (data) => settle(() => resolve(data)),
        fail: (error) => settle(() => reject(error)),
      })
    })
  }
  peek(): Bars | Trades | null {
    return this.memory
  }
  async prefetch(request: ViewRequest): Promise<void> {
    this.prefetched.push(request)
  }
  async bars({ from }: BarsRequest): Promise<Bars> {
    return barsOf(HOUR, [[Number(from), 1, 2]])
  }
  trades(): Promise<Trades> {
    return Promise.reject(new Error('Not used here'))
  }
  async footprint(request: FootprintRequest): Promise<Footprint> {
    if (!this.hasBins) throw new Error('This dataset has no bins')
    this.footprints.push(request)
    return cellsOf(HOUR, [[Number(request.from), 1]])
  }
  close(): void {}

  call(index: number): Call {
    const call = this.calls[index]
    if (!call) throw new Error(`There was no request ${index}`)
    return call
  }
}

const coarse = barsOf(4 * HOUR, [[START, 1, 2]])
const fine = barsOf(HOUR / 2, [[START, 1, 2]])

describe('Loader', () => {
  let market: ManualMarket
  let loader: Loader
  let changes: number

  beforeEach(() => {
    vi.useFakeTimers({ now: 10_000 })
    market = new ManualMarket()
    changes = 0
    loader = new Loader(market, { onChange: () => changes++, prefetch: true })
    return () => vi.useRealTimers()
  })

  it('shows what is in memory at once, then the full answer', async () => {
    market.memory = coarse
    loader.update(target(0, 24), true)
    expect(loader.main?.data).toBe(coarse)
    expect(loader.final).toBe(false)
    expect(loader.state.kind).toBe('loading')

    await market.call(0).answer(fine)
    expect(loader.main?.data).toBe(fine)
    expect(loader.final).toBe(true)
    expect(loader.state.kind).toBe('idle')
    expect(changes).toBe(1)
  })

  it('asks for more than the screen shows, so a short pan needs no request', async () => {
    loader.update(target(0, 24), true)
    await market.call(0).answer(fine)
    loader.update(target(5, 24), true)
    expect(loader.final).toBe(true)
    loader.update(target(7, 24), true)
    expect(loader.final).toBe(false)
    expect(market.calls).toHaveLength(2)
  })

  it('cancels a request the view has left behind, and ignores its answer', async () => {
    loader.update(target(0, 24), true)
    loader.update(target(300, 24), true)
    expect(market.call(0).request.signal?.aborted).toBe(true)
    expect(market.call(1).request.signal?.aborted).toBe(false)
    await market.call(0).answer(coarse)
    expect(loader.main).toBeNull()
    await market.call(1).answer(fine)
    expect(loader.main?.data).toBe(fine)
  })

  it('keeps the old picture until the new one is here', async () => {
    loader.update(target(0, 24), true)
    await market.call(0).answer(fine)
    loader.update(target(10, 24), true)
    expect(loader.main?.data).toBe(fine)
    expect(loader.final).toBe(false)
  })

  it('asks for volume by price on screen only, as the reader does not limit it', async () => {
    const shown = target(0, 12, '1h')
    loader.update(shown, true)
    await vi.advanceTimersByTimeAsync(0)
    expect(loader.final).toBe(true)
    expect(market.footprints).toEqual([expect.objectContaining({ ...shown.view, timeframe: '1h' })])
  })

  it('keeps volume by price on screen during a pan, whatever is in memory', async () => {
    loader.update(target(0, 12, '1h'), true)
    await vi.advanceTimersByTimeAsync(0)
    const cells = loader.main?.cells
    market.memory = tradesOf([[START, 1, 2]])
    loader.update(target(1, 12, '1h'), false)
    expect(loader.main?.cells).toBe(cells)
    expect(loader.under?.data).toBe(market.memory)
    expect(loader.final).toBe(false)
    await vi.advanceTimersByTimeAsync(200)
    loader.update(target(1, 12, '1h'), true)
    await vi.advanceTimersByTimeAsync(0)
    expect(loader.main?.cells).not.toBe(cells)
    expect(loader.final).toBe(true)
  })

  it('puts coarser data from memory underneath where the fine data ends', async () => {
    loader.update(target(0, 24), true)
    await market.call(0).answer(fine)
    market.memory = coarse
    loader.update(target(15, 24), true)
    expect(loader.main?.data).toBe(fine)
    expect(loader.under?.data).toBe(coarse)
  })

  it('does not call a coarse answer final once the view has zoomed in and stopped', async () => {
    loader.update(target(0, 24), true)
    await market.call(0).answer(coarse)
    loader.update(target(8, 20), false)
    expect(loader.final).toBe(true)
    loader.update(target(8, 20), true)
    expect(loader.final).toBe(false)
  })

  it('spaces out requests while the view keeps moving', () => {
    loader.update(target(0, 24), false)
    loader.update(target(300, 24), false)
    loader.update(target(330, 24), false)
    expect(market.calls).toHaveLength(1)
    vi.advanceTimersByTime(89)
    expect(changes).toBe(0)
    vi.advanceTimersByTime(1)
    expect(changes).toBe(1)
    loader.update(target(360, 24), false)
    expect(market.calls).toHaveLength(2)
  })

  it('reports a failure, does not repeat it by itself, and tries again when asked', async () => {
    market.memory = coarse
    loader.update(target(0, 24), true)
    await market.call(0).fail(new Error('The server answered with status 500'))
    expect(loader.state).toMatchObject({ kind: 'failed', error: { message: /500/ } })
    expect(loader.main?.data).toBe(coarse)
    expect(loader.final).toBe(false)
    loader.update(target(0, 24), true)
    loader.update(target(1, 24), true)
    expect(market.calls).toHaveLength(1)

    loader.retry()
    expect(loader.state.kind).toBe('loading')
    await market.call(1).answer(fine)
    expect(loader.final).toBe(true)
  })

  it('tries by itself after a failure once the view is somewhere else', async () => {
    loader.update(target(0, 24), true)
    await market.call(0).fail(new Error('offline'))
    loader.update(target(300, 24), true)
    expect(market.calls).toHaveLength(2)
  })

  it('reports a failed volume by price request like any other', async () => {
    market.hasBins = false
    loader.update(target(0, 24, '2h'), true)
    await vi.advanceTimersByTimeAsync(0)
    expect(loader.state.kind).toBe('failed')
  })

  it('loads neighbours once the view has settled, and only once', async () => {
    loader.update(target(0, 24), true)
    await market.call(0).answer(fine)
    for (let i = 0; i < 5; i++) loader.update(target(0, 24), true)
    expect(market.prefetched).toHaveLength(0)
    vi.advanceTimersByTime(1_000)
    loader.update(target(0, 24), true)
    vi.advanceTimersByTime(1_000)
    expect(market.prefetched).toHaveLength(1)
  })
})

describe('plans', () => {
  it('never asks for a time before 1970', () => {
    expect(planFor({ ...target(0, 24), view: { from: 1_000, to: 10_000 } }).range.from).toBe(0)
  })

  it('suits a target only within its range, zoom and kind', () => {
    const plan = planFor(target(0, 24))
    expect(suits(plan, target(3, 24), 1.35)).toBe(true)
    expect(suits(plan, target(3, 12), 1.35)).toBe(false)
    expect(suits(plan, target(10, 24), 1.35)).toBe(false)
    expect(suits(plan, target(0, 24, '1h'), 1.35)).toBe(false)
  })
})
