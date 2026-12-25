import { afterAll, afterEach, beforeAll, describe, expect, test, vi } from 'vitest'
import { Cache } from '../src/cache.js'
import { Http } from '../src/http.js'
import {
  type Bars,
  ClosedError,
  CorruptFileError,
  type FetchEvent,
  ManifestError,
  open,
  RequestError,
  TapeTilesError,
  TooManyTradesError,
} from '../src/index.js'
import { Loader } from '../src/loader.js'
import type { DataFile } from '../src/manifest.js'
import { type Exchange, FixtureServer, fixtureManifest, readFixture } from './support/server.js'

const DAY = 86_400_000
const JANUARY_TRADES = 'trades/2024-01-000-16e858c9ede231bf.parquet'
const JANUARY_MINUTES = 'bars/1m/2024-01-000-03a95a9471878bb4.parquet'

/** Six hours in the middle of January: one row group of 1m bars, and a few hundred trades. */
const morning = { from: Date.UTC(2024, 0, 5), to: Date.UTC(2024, 0, 5, 6) }

let server: FixtureServer

beforeAll(async () => {
  server = await FixtureServer.start()
})
afterEach(() => server.reset())
afterAll(() => server.stop())

const file = (path: string) =>
  fixtureManifest()
    .levels.flatMap(({ files }: { files: { path: string }[] }) => files)
    .concat(fixtureManifest().trades.files, fixtureManifest().bins.files)
    .find((entry: { path: string }) => entry.path === path)

/** Holds back every data request until `open` is called. */
function gate(): { open: () => void; arrived: (count: number) => Promise<void> } {
  let release = () => {}
  const opened = new Promise<void>((resolve) => {
    release = resolve
  })
  server.intercept = async ({ hit }) => {
    if (hit.path !== 'manifest.json') await opened
    return false
  }
  return { open: release, arrived: (count) => until(() => server.dataHits.length >= count) }
}

function rangeOf(hit: number): [start: number, end: number] {
  const range = server.dataHits[hit]?.range
  if (!range) throw new Error(`Request ${hit} has no range`)
  return range
}

async function until(done: () => boolean): Promise<void> {
  const deadline = Date.now() + 5_000
  while (!done()) {
    if (Date.now() > deadline) throw new Error('Waited too long')
    await pause(5)
  }
}

interface Level {
  files: DataFile[]
}

function send({ response, hit, body }: Exchange, status: number, headers = {}, part?: Buffer) {
  const [start, end] = hit.range ?? [0, body.length]
  response.writeHead(status, headers).end(part ?? body.subarray(start, end))
  return true
}

const pause = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

const isData = ({ hit }: Exchange) => hit.path !== 'manifest.json'

async function failure(promise: Promise<unknown>): Promise<Error> {
  try {
    await promise
  } catch (error) {
    return error as Error
  }
  throw new Error('Expected a rejection')
}

describe('opening', () => {
  test('describes the dataset', async () => {
    const { info } = await open(server.url)
    expect(info).toMatchObject({
      symbol: 'SYNTH-USD',
      priceDecimals: 2,
      first: 1_703_894_400_000,
      last: 1_706_918_152_929.642,
      end: 1_706_918_152_929.643,
      trades: 96_751,
      timeframes: ['1s', '10s', '1m', '5m', '30m', '4h', '1d'],
      binSize: 0.5,
      gaps: [{ from: 1_704_866_400_000, to: 1_704_877_200_000, kind: 'halt' }],
      source: { name: 'Synthetic trades', synthetic: true, licence: 'CC0-1.0' },
    })
    expect(info.files).toHaveLength(21)
    expect(info.bytes).toBe(info.files.reduce((total, { bytes }) => total + bytes, 0))
  })

  test('first to end holds every trade, and last alone would leave some out', async () => {
    const market = await open(server.url)
    const { first, last, end, trades: limit } = market.info
    const count = async (from: number, to: number) =>
      (await market.trades({ from, to, limit })).time.length
    expect(await count(first, end)).toBe(limit)
    expect(await count(last, end)).toBeGreaterThan(0)
    expect((await count(first, last)) + (await count(last, end))).toBe(limit)
    const view = await market.view({ from: first, to: end, width: 100, maxTrades: limit })
    expect(view).toMatchObject({ kind: 'trades', time: { length: limit } })
  })

  test('sends extra headers with every request and accepts a URL object', async () => {
    const market = await open(new URL(server.url), { headers: { Authorization: 'Bearer test' } })
    await market.bars({ ...morning, timeframe: '1m' })
    expect(server.hits.length).toBeGreaterThan(1)
    expect(server.hits.every(({ headers }) => headers.authorization === 'Bearer test')).toBe(true)
  })

  test('uses the given fetch', async () => {
    const asked: string[] = []
    const custom: typeof fetch = (input, init) => {
      asked.push(String(input))
      return fetch(input, init)
    }
    await open(server.url, { fetch: custom })
    expect(asked).toEqual([server.url])
  })

  test('reports a missing manifest, a wrong one and a bad address', async () => {
    const missing = await failure(open(server.url.replace('manifest', 'nothing')))
    expect(missing).toBeInstanceOf(RequestError)
    expect(missing).toMatchObject({ status: 404, url: expect.stringContaining('nothing.json') })
    server.setManifest({ format: 'other' })
    expect(await failure(open(server.url))).toBeInstanceOf(ManifestError)
    expect(await failure(open('not an address'))).toBeInstanceOf(TypeError)
    expect(await failure(open(server.url, { cacheBytes: -1 }))).toBeInstanceOf(RangeError)
  })

  test('can be cancelled', async () => {
    const reason = new Error('changed my mind')
    expect(await failure(open(server.url, { signal: AbortSignal.abort(reason) }))).toBe(reason)
    const controller = new AbortController()
    server.intercept = () => {
      controller.abort(reason)
      return true
    }
    expect(await failure(open(server.url, { signal: controller.signal }))).toBe(reason)
    await until(() => server.hits.at(-1)?.aborted === true)
  })

  test('a mistake in onFetch is an uncaught error, and the load goes on', async () => {
    const mistake = new Error('a mistake in the page')
    const uncaught: unknown[] = []
    const listeners = process.listeners('uncaughtException')
    process.removeAllListeners('uncaughtException')
    process.on('uncaughtException', (error) => uncaught.push(error))
    try {
      const onFetch = () => {
        throw mistake
      }
      const market = await open(server.url, { onFetch })
      const bars = await market.bars({ ...morning, timeframe: '1d' })
      expect(bars.time.length).toBeGreaterThan(0)
      await until(() => uncaught.length > 0)
      expect(uncaught).toEqual([mistake])
    } finally {
      process.removeAllListeners('uncaughtException')
      for (const listener of listeners) process.on('uncaughtException', listener)
    }
  })
})

describe('requests for a zoom', () => {
  test('start with one small file, then fetch one footer and one row group per step', async () => {
    const events: FetchEvent[] = []
    const market = await open(server.url, { onFetch: (event) => events.push(event) })
    const { first, last } = market.info

    const overview = await market.view({ from: first, to: last, width: 20, maxTrades: 0 })
    expect(overview).toMatchObject({ kind: 'bars', timeframe: '1d' })
    expect(server.dataHits).toHaveLength(1)
    expect(server.dataHits[0]?.range).toBeNull()

    // Two days of 1m bars sit in one row group of a file that is too large to fetch whole.
    server.hits = []
    const from = Date.UTC(2024, 0, 5)
    const zoom = await market.view({ from, to: from + 2 * DAY, width: 1440, maxTrades: 0 })
    expect(zoom).toMatchObject({ kind: 'bars', timeframe: '1m' })
    const { bytes, footer_bytes: footer } = file(JANUARY_MINUTES)
    expect(server.dataHits.map(({ path }) => path)).toEqual([JANUARY_MINUTES, JANUARY_MINUTES])
    const [footerStart, footerEnd] = rangeOf(0)
    expect(footerEnd).toBe(bytes)
    expect(footerStart).toBeLessThanOrEqual(bytes - footer)
    expect(footerStart).toBeGreaterThan(bytes - footer - 1024)
    const [start, end] = rangeOf(1)
    expect(start).toBe(0)
    // The notional column, about a quarter of the row group, was not asked for.
    expect(end - start).toBeLessThan(80_000)

    // Everything in the same row group is now free.
    server.hits = []
    expect(market.stats.cacheHits).toBe(0)
    await market.view({ from: from + DAY / 2, to: from + DAY, width: 360, maxTrades: 0 })
    expect(server.hits).toHaveLength(0)
    expect(market.stats.cacheHits).toBe(1)

    expect(market.stats.requests).toBe(4)
    const manifestBytes = readFixture('manifest.json').length
    const fetched = events.reduce((total, event) => total + event.end - event.start, 0)
    expect(market.stats.bytes).toBe(manifestBytes + fetched)
    expect(events).toHaveLength(3)
    expect(events[1]).toMatchObject({ path: JANUARY_MINUTES, size: bytes, end: bytes })
    expect(events.every(({ duration }) => duration > 0)).toBe(true)
  })

  test('start and end where a browser cuts what it caches', async () => {
    const market = await open(server.url)
    await market.bars({ ...morning, timeframe: '1m' })
    await market.bars({ ...morning, timeframe: '10s', notional: true })
    await market.trades(morning)
    const parts = server.dataHits.filter(({ range }) => range !== null)
    expect(parts.length).toBeGreaterThan(5)
    for (const { path, range } of parts) {
      const [start, end] = range as [number, number]
      const { bytes } = file(path)
      expect(start % 1024).toBe(0)
      expect(end === bytes || (end < bytes && end % 1024 === 0)).toBe(true)
    }
  })

  test('a view that needs a waiting prefetch does not wait for its turn', async () => {
    const market = await open(server.url)
    const held = gate()
    const february = Date.UTC(2024, 1, 1)
    const day = { from: february - DAY, to: february }
    const prefetch = market.prefetch({ ...day, width: 800, maxTrades: 0 })
    await held.arrived(2)
    const view = market.bars({ from: february, to: february + DAY, timeframe: '1m' })
    await held.arrived(3)
    expect(server.dataHits[2]?.path).toMatch(/^bars\/1m\/2024-02/)
    held.open()
    expect((await view).time.length).toBeGreaterThan(0)
    await prefetch
    // Both used the same download.
    const paths = server.dataHits.map(({ path }) => path)
    expect(paths.filter((path) => path.startsWith('bars/1m/2024-02'))).toHaveLength(1)
  })

  test('the notional column alone is added later', async () => {
    const market = await open(server.url)
    await market.bars({ ...morning, timeframe: '1m' })
    server.hits = []
    const bars = await market.bars({ ...morning, timeframe: '1m', notional: true })
    expect(bars.notional?.length).toBe(bars.time.length)
    expect(server.dataHits).toHaveLength(1)
    const [start, end] = rangeOf(0)
    expect(end - start).toBeLessThan(30_000)
  })

  test('neighbouring row groups share a request', async () => {
    const market = await open(server.url)
    const { first, last } = market.info
    await market.trades({ from: first, to: last + 1, limit: 100_000 })
    const january = server.dataHits.filter(({ path }) => path === JANUARY_TRADES)
    expect(january).toHaveLength(2)
  })

  test('at most four run at once, and a prefetch uses only two', async () => {
    const market = await open(server.url)
    server.reset()
    server.intercept = async () => {
      await pause(30)
      return false
    }
    const { first, last } = market.info
    const range = { from: first, to: last }
    await Promise.all(
      market.info.timeframes.map((timeframe) => market.bars({ ...range, timeframe })),
    )
    expect(server.mostRunning).toBe(4)

    const other = await open(server.url)
    server.mostRunning = 0
    await other.prefetch({ from: Date.UTC(2024, 0, 31), to: Date.UTC(2024, 1, 1), width: 800 })
    expect(server.mostRunning).toBe(2)
  })

  test('a prefetch leaves two places free, even when it needs more', async () => {
    const market = await open(server.url)
    const held = gate()
    // Bars of one minute from January and February, and of five minutes for the zoom out.
    const day = { from: Date.UTC(2024, 0, 31), to: Date.UTC(2024, 1, 1) }
    const prefetch = market.prefetch({ ...day, width: 800, maxTrades: 0 })
    await held.arrived(2)
    await pause(50)
    expect(server.dataHits).toHaveLength(2)
    const urgent = [
      market.bars({ ...day, timeframe: '1d' }),
      market.bars({ ...day, timeframe: '4h' }),
    ]
    await held.arrived(4)
    expect(server.dataHits.slice(2).map(({ path }) => path.split('/')[1])).toEqual(['1d', '4h'])
    held.open()
    await Promise.all([prefetch, ...urgent])
    expect(new Set(server.dataHits.map(({ path }) => path)).size).toBe(5)
  })
})

describe('choosing what to show', () => {
  test('the finest level with at most two bars per pixel', async () => {
    const market = await open(server.url)
    const from = Date.UTC(2024, 0, 5)
    const show = async (span: number, width: number) =>
      ((await market.view({ from, to: from + span, width, maxTrades: 0 })) as Bars).timeframe
    expect(await show(DAY, 720)).toBe('1m')
    expect(await show(DAY, 719)).toBe('5m')
    expect(await show(DAY, 144)).toBe('5m')
    expect(await show(DAY, 143)).toBe('30m')
    expect(await show(DAY, 43_200)).toBe('1s')
    expect(await show(DAY, 1)).toBe('1d')
    expect(await show(20 * DAY, 1)).toBe('1d')
  })

  test('trades when few enough are in range', async () => {
    const market = await open(server.url)
    const counted = await market.trades(morning)
    const count = counted.time.length
    expect(count).toBeGreaterThan(200)
    const view = (maxTrades?: number) =>
      market.view({ ...morning, width: 1000, ...(maxTrades !== undefined && { maxTrades }) })
    expect(await view()).toEqual(counted)
    expect(await view(0)).toMatchObject({ kind: 'bars' })
    // Never more than asked for, even when the estimate was too low.
    for (const maxTrades of [count - 1, count >> 1, 10]) {
      const shown = await view(maxTrades)
      expect(shown.kind === 'bars' || shown.time.length <= maxTrades).toBe(true)
    }
  })

  test('too many trades fail before anything is downloaded', async () => {
    const market = await open(server.url)
    const { first, last } = market.info
    const error = await failure(market.trades({ from: first, to: last }))
    expect(error).toBeInstanceOf(TooManyTradesError)
    expect(error).toMatchObject({ limit: 50_000 })
    expect((error as TooManyTradesError).count).toBeGreaterThan(50_000)
    expect(server.dataHits).toHaveLength(0)

    const inside = { from: Date.UTC(2024, 0, 2), to: Date.UTC(2024, 0, 30) }
    // Three complete row groups of 16,384 trades lie inside for certain.
    expect(await failure(market.trades({ ...inside, limit: 40_000 }))).toMatchObject({
      limit: 40_000,
      count: 49_152,
    })
    expect(server.dataHits).toHaveLength(1)

    const exact = (await market.trades(morning)).time.length
    await expect(market.trades({ ...morning, limit: exact })).resolves.toBeDefined()
    expect(await failure(market.trades({ ...morning, limit: exact - 1 }))).toMatchObject({
      count: exact,
      limit: exact - 1,
    })
  })

  test('requests that make no sense are refused', async () => {
    const market = await open(server.url)
    const wrong = [
      market.view({ ...morning, width: 0 }),
      market.view({ ...morning, width: Number.NaN }),
      market.view({ ...morning, width: 100, maxTrades: -1 }),
      market.view({ from: morning.to, to: morning.from, width: 100 }),
      market.bars({ from: Number.NaN, to: 1, timeframe: '1m' }),
      market.bars({ from: new Date('nonsense'), to: 1, timeframe: '1m' }),
      market.bars({ ...morning, timeframe: '1w' }),
      market.bars({ ...morning, timeframe: '0m' }),
      market.bars({ ...morning, timeframe: '99999999999999d' }),
      market.trades({ ...morning, limit: -1 }),
      market.footprint({ ...morning, timeframe: '90s' }),
    ]
    for (const request of wrong) expect(await failure(request)).toBeInstanceOf(RangeError)
  })

  test('a footprint needs bins', async () => {
    server.setManifest({ ...fixtureManifest(), bins: null })
    const market = await open(server.url)
    expect(market.info.binSize).toBeNull()
    const error = await failure(market.footprint({ ...morning, timeframe: '5m' }))
    expect(error).toBeInstanceOf(TapeTilesError)
    expect(error.message).toMatch(/no bins/)
  })
})

describe('peek and prefetch', () => {
  test('peek answers from memory only, with the finest level that covers the range', async () => {
    const market = await open(server.url)
    const { first, last } = market.info
    const request = { ...morning, width: 1000, maxTrades: 0 }
    expect(market.peek(request)).toBeNull()

    await market.view({ from: first, to: last, width: 20, maxTrades: 0 })
    server.hits = []
    expect(market.peek(request)).toMatchObject({ kind: 'bars', timeframe: '1d' })
    await market.bars({ ...morning, timeframe: '30m' })
    expect(market.peek(request)).toMatchObject({ timeframe: '30m' })
    const exact = await market.view(request)
    expect(market.peek(request)).toEqual(exact)
    // The 1m bars reach only to the middle of January, so a wider range needs 30m bars again.
    expect(market.peek({ ...request, to: last })).toMatchObject({ kind: 'bars' })

    const trades = await market.view({ ...morning, width: 1000 })
    const { requests } = market.stats
    expect(market.peek({ ...morning, width: 1000 })).toEqual(trades)
    expect(market.stats.requests).toBe(requests)
  })

  test('peek never gives more bars than fit, even when only finer ones are in memory', async () => {
    const market = await open(server.url)
    await market.bars({ ...morning, timeframe: '1m' })
    // Six hours are 360 minutes, at two bars per pixel.
    expect(market.peek({ ...morning, width: 180, maxTrades: 0 })).toMatchObject({ timeframe: '1m' })
    expect(market.peek({ ...morning, width: 179, maxTrades: 0 })).toBeNull()
  })

  test('prefetch makes the next pan and zoom free', async () => {
    const market = await open(server.url)
    const from = Date.UTC(2024, 0, 5)
    const request = { from, to: from + DAY, width: 720, maxTrades: 0 }
    await market.view(request)
    await market.prefetch(request)
    server.hits = []
    await market.view({ ...request, from: from + DAY, to: from + 2 * DAY })
    await market.view({ ...request, from: from - DAY, to: from })
    await market.view({ ...request, from: from + DAY / 4, to: from + (3 * DAY) / 4 })
    await market.view({ ...request, from: from - DAY / 2, to: from + (3 * DAY) / 2 })
    expect(server.hits).toHaveLength(0)
  })

  test('prefetch never rejects', async () => {
    const market = await open(server.url)
    server.intercept = (exchange) => send(exchange, 404)
    await expect(market.prefetch({ ...morning, width: 100 })).resolves.toBeUndefined()
    await expect(market.prefetch({ ...morning, width: -1 })).resolves.toBeUndefined()
    market.close()
    await expect(market.prefetch({ ...morning, width: 100 })).resolves.toBeUndefined()
  })

  test('a view overtakes a prefetch that is waiting', async () => {
    const market = await open(server.url)
    const held = gate()
    const prefetch = market.prefetch({ ...morning, width: 300, maxTrades: 0 })
    await held.arrived(2)
    const view = market.bars({ ...morning, timeframe: '4h' })
    await held.arrived(3)
    expect(server.dataHits[2]?.path).toMatch(/^bars\/4h/)
    held.open()
    await Promise.all([prefetch, view])
  })
})

describe('the cache', () => {
  test('forgets the oldest data when it is full', async () => {
    const market = await open(server.url, { cacheBytes: 400_000 })
    await market.bars({ ...morning, timeframe: '1m' })
    await market.bars({ ...morning, timeframe: '10s' })
    server.hits = []
    await market.bars({ ...morning, timeframe: '10s' })
    expect(server.hits).toHaveLength(0)
    await market.bars({ ...morning, timeframe: '1m' })
    expect(server.hits.length).toBeGreaterThan(0)
  })

  test('memory for an answer follows its own size, not that of its source', async () => {
    const market = await open(server.url)
    const { first, end } = market.info
    let reserved = 0
    class Counted extends Float64Array {
      constructor(...values: unknown[]) {
        super(...(values as [number]))
        if (typeof values[0] === 'number') reserved += this.byteLength
      }
    }
    vi.stubGlobal('Float64Array', Counted)
    try {
      const footprint = await market.footprint({ from: first, to: end, timeframe: '30d' })
      const bars = await market.bars({ from: first, to: end, timeframe: '1m' })
      const answer = 6 * footprint.time.byteLength + 9 * bars.time.byteLength
      expect(answer).toBeGreaterThan(2 * 9 * 8 * 1024)
      // Doubling reserves up to twice the answer, and as much again on the way there.
      expect(reserved).toBeLessThan(5 * answer)
    } finally {
      vi.unstubAllGlobals()
    }
  })

  test('a read that needs more than fits still works', async () => {
    const small = await open(server.url, { cacheBytes: 0 })
    const large = await open(server.url)
    const { first, last } = small.info
    const request = { from: first, to: last, limit: 100_000 }
    const [a, b] = await Promise.all([small.trades(request), small.trades(request)])
    expect(a).toEqual(await large.trades(request))
    expect(b).toEqual(a)
  })
})

describe('sharing and cancelling', () => {
  test('two callers share one download', async () => {
    const market = await open(server.url)
    const held = gate()
    const request = { ...morning, timeframe: '1m' }
    const both = Promise.all([market.bars(request), market.bars(request)])
    await held.arrived(1)
    held.open()
    const [a, b] = await both
    expect(a).toEqual(b)
    expect(server.dataHits).toHaveLength(2)
  })

  test('one caller can leave without stopping the other', async () => {
    const market = await open(server.url)
    const held = gate()
    const controller = new AbortController()
    const request = { ...morning, timeframe: '1m' }
    const leaving = failure(market.bars({ ...request, signal: controller.signal }))
    const staying = market.bars(request)
    await held.arrived(1)
    controller.abort()
    expect((await leaving).name).toBe('AbortError')
    held.open()
    expect((await staying).time.length).toBeGreaterThan(0)
    expect(server.dataHits.map(({ aborted }) => aborted)).toEqual([false, false])
  })

  test('the request stops once nobody needs it, and can be made again', async () => {
    const market = await open(server.url)
    const held = gate()
    const controllers = [new AbortController(), new AbortController()]
    const leaving = controllers.map(({ signal }) =>
      failure(market.bars({ ...morning, timeframe: '1m', signal })),
    )
    await held.arrived(1)
    controllers[0]?.abort()
    await leaving[0]
    await pause(30)
    expect(server.dataHits[0]?.aborted).toBe(false)
    controllers[1]?.abort()
    await leaving[1]
    await until(() => server.dataHits[0]?.aborted === true)

    held.open()
    const bars = await market.bars({ ...morning, timeframe: '1m' })
    expect(bars.time.length).toBeGreaterThan(0)
  })

  test('a request that is still waiting for its turn is never sent', async () => {
    const market = await open(server.url)
    const held = gate()
    const { first, last } = market.info
    const busy = ['1s', '10s'].map((timeframe) => market.bars({ from: first, to: last, timeframe }))
    await held.arrived(4)
    const controller = new AbortController()
    const waiting = failure(
      market.footprint({ ...morning, timeframe: '1m', signal: controller.signal }),
    )
    controller.abort()
    await waiting
    held.open()
    await Promise.all(busy)
    expect(server.hits.some(({ path }) => path.startsWith('bins/'))).toBe(false)
  })

  test('a signal that has already fired sends nothing', async () => {
    const market = await open(server.url)
    const reason = new Error('too late')
    const signal = AbortSignal.abort(reason)
    expect(await failure(market.view({ ...morning, width: 100, signal }))).toBe(reason)
    expect(server.dataHits).toHaveLength(0)
  })

  test('close cancels what is running and refuses what comes later', async () => {
    const market = await open(server.url)
    const held = gate()
    const running = failure(market.bars({ ...morning, timeframe: '1m' }))
    await held.arrived(1)
    market.close()
    expect(await running).toBeInstanceOf(ClosedError)
    await until(() => server.dataHits[0]?.aborted === true)
    expect(await failure(market.bars({ ...morning, timeframe: '1m' }))).toBeInstanceOf(ClosedError)
    expect(await failure(market.trades(morning))).toBeInstanceOf(ClosedError)
    expect(await failure(market.view({ ...morning, width: 9 }))).toBeInstanceOf(ClosedError)
    expect(market.peek({ ...morning, width: 9 })).toBeNull()
    market.close()
  })
})

describe('servers that misbehave', () => {
  test('one that ignores Range is read correctly when the file is small', async () => {
    const normal = await open(server.url)
    const expected = await normal.bars({ ...morning, timeframe: '1m' })
    server.reset()
    const market = await open(server.url)
    server.intercept = (exchange) => isData(exchange) && send(exchange, 200, {}, exchange.body)
    expect(await market.bars({ ...morning, timeframe: '1m' })).toEqual(expected)
    // The whole file came with the first request, so nothing is asked twice.
    expect(server.dataHits).toHaveLength(1)
  })

  test('one that ignores Range is refused when the file is large', async () => {
    const manifest = fixtureManifest()
    const entry = manifest.levels[2].files[1]
    entry.bytes = 50_000_000
    server.setManifest(manifest)
    const market = await open(server.url)
    server.intercept = (exchange) => {
      if (!isData(exchange)) return false
      exchange.response.writeHead(200)
      exchange.response.write(Buffer.alloc(100_000))
      return true
    }
    const error = await failure(market.bars({ ...morning, timeframe: '1m' }))
    expect(error).toBeInstanceOf(RequestError)
    expect(error).toMatchObject({ status: 200, message: expect.stringMatching(/Range/) })
    expect(market.stats.bytes).toBeLessThan(10_000)
    await until(() => server.dataHits[0]?.aborted === true)
  })

  test('a wrong Content-Range is refused', async () => {
    const market = await open(server.url)
    // The right one is bytes 165888-168041/168042.
    for (const header of [
      'bytes 0-2153/168042',
      'bytes 165888-168040/168042',
      'bytes 165888-168041/999',
      'nonsense',
    ]) {
      server.intercept = (exchange) =>
        isData(exchange) && send(exchange, 206, { 'Content-Range': header })
      const error = await failure(market.bars({ ...morning, timeframe: '1m' }))
      expect(error).toBeInstanceOf(RequestError)
      expect(error.message).toContain(header)
    }
  })

  test('a hidden Content-Range is accepted when the length is right', async () => {
    const market = await open(server.url)
    server.intercept = (exchange) => isData(exchange) && send(exchange, 206)
    expect((await market.bars({ ...morning, timeframe: '1m' })).time.length).toBeGreaterThan(0)
  })

  test('answers that are too short or too long are refused without a retry', async () => {
    const market = await open(server.url)
    for (const [length, message] of [
      [100, /stopped after 100 of 2154 bytes/],
      [0, /stopped after 0 of 2154 bytes/],
      [2155, /longer than the expected 2154 bytes/],
    ] as const) {
      server.reset()
      server.intercept = (exchange) =>
        isData(exchange) && send(exchange, 206, {}, Buffer.alloc(length))
      const error = await failure(market.bars({ ...morning, timeframe: '1m' }))
      expect(error).toBeInstanceOf(RequestError)
      expect(error.message).toMatch(message)
      expect(server.dataHits).toHaveLength(1)
    }
  })

  test('a connection that drops half way is retried', async () => {
    const market = await open(server.url)
    let drops = 2
    server.intercept = (exchange) => {
      if (!isData(exchange) || drops-- <= 0) return false
      const { response, body } = exchange
      response.writeHead(206, { 'Content-Length': 2154 })
      response.write(body.subarray(0, 700))
      setTimeout(() => response.destroy(), 10)
      return true
    }
    const bars = await market.bars({ ...morning, timeframe: '1m' })
    expect(bars.time.length).toBeGreaterThan(0)
    expect(server.dataHits).toHaveLength(4)
    expect(market.stats.requests).toBe(3)
  })

  test.each([429, 500, 503])('status %i is retried, but not for ever', async (status) => {
    const market = await open(server.url)
    server.intercept = (exchange) => isData(exchange) && send(exchange, status)
    const error = await failure(market.bars({ ...morning, timeframe: '1m' }))
    expect(error).toBeInstanceOf(RequestError)
    expect(error).toMatchObject({ status, url: expect.stringContaining(JANUARY_MINUTES) })
    expect(server.dataHits).toHaveLength(3)
    // A failure is not remembered.
    server.reset()
    expect((await market.bars({ ...morning, timeframe: '1m' })).time.length).toBeGreaterThan(0)
  })

  test.each([400, 403, 404, 416])('status %i is final', async (status) => {
    const market = await open(server.url)
    server.intercept = (exchange) => isData(exchange) && send(exchange, status)
    expect(await failure(market.bars({ ...morning, timeframe: '1m' }))).toMatchObject({ status })
    expect(server.dataHits).toHaveLength(1)
  })

  test('Retry-After is respected', async () => {
    const market = await open(server.url)
    let busy = true
    server.intercept = (exchange) => {
      if (!isData(exchange) || !busy) return false
      busy = false
      return send(exchange, 429, { 'Retry-After': '1' })
    }
    const began = performance.now()
    await market.bars({ ...morning, timeframe: '1d' })
    expect(performance.now() - began).toBeGreaterThan(950)
  })

  test('nothing is retried after an abort', async () => {
    const market = await open(server.url)
    const controller = new AbortController()
    server.intercept = (exchange) => isData(exchange) && send(exchange, 503)
    const request = failure(market.bars({ ...morning, timeframe: '1m', signal: controller.signal }))
    await until(() => server.dataHits.length === 1)
    controller.abort()
    await request
    await pause(400)
    expect(server.dataHits).toHaveLength(1)
  })

  test('an unreachable host is reported with its address and cause', async () => {
    const error = await failure(open('http://127.0.0.1:1/manifest.json'))
    expect(error).toBeInstanceOf(RequestError)
    expect(error).toMatchObject({ status: null, url: 'http://127.0.0.1:1/manifest.json' })
    expect(error.cause).toBeInstanceOf(Error)
  })
})

describe('servers that fall silent', () => {
  const { path, bytes } = file(JANUARY_MINUTES)
  const minutes = { path, bytes } as DataFile
  const { signal } = new AbortController()
  /** Gives up after a short silence instead of the usual 20 seconds. */
  const impatient = (maxSilenceMs: number) =>
    new Http(new URL(server.url), {}, { requests: 0, bytes: 0, cacheHits: 0 }, maxSilenceMs)

  test('four that never answer make room for others, and are asked again', async () => {
    const loader = new Loader(impatient(300), new Cache(0))
    let silent = 4
    server.intercept = () => silent-- > 0
    const files: DataFile[] = fixtureManifest().levels.map((level: Level) => level.files[0])
    const sizes = files.slice(0, 5).map(async (file) => {
      const decode = ({ length }: Uint8Array) => ({ value: length, bytes: 0 })
      const resource = { key: file.path, file, start: 0, end: file.bytes, decode }
      const context = { signal, background: false, usedNetwork: false }
      return (await loader.load([resource], context)).values[0]
    })
    expect(await Promise.all(sizes)).toEqual(files.slice(0, 5).map(({ bytes }) => bytes))
    expect(server.hits).toHaveLength(9)
  })

  test('one that stops half way fails after three attempts', async () => {
    server.intercept = ({ response, body }) => {
      response.writeHead(200, { 'Content-Length': bytes })
      response.write(body.subarray(0, 1000))
      return true
    }
    const error = await failure(impatient(100).file(minutes, 0, bytes, signal))
    expect(error).toBeInstanceOf(RequestError)
    expect(error).toMatchObject({ status: null, url: expect.stringContaining(path) })
    expect(error.message).toContain('No data arrived for 0.1 seconds')
    expect(server.hits).toHaveLength(3)
    await until(() => server.hits.every(({ aborted }) => aborted))
  })

  test('a slow one may take its time as long as bytes keep coming', async () => {
    server.intercept = async ({ response, body }) => {
      response.writeHead(200, { 'Content-Length': bytes })
      for (let part = 0; part < 8; part++) {
        await pause(100)
        response.write(body.subarray((part * bytes) / 8, ((part + 1) * bytes) / 8))
      }
      response.end()
      return true
    }
    const { bytes: received } = await impatient(400).file(minutes, 0, bytes, signal)
    expect(Buffer.from(received).equals(readFixture(path))).toBe(true)
    expect(server.hits).toHaveLength(1)
  })

  test('the limit is 20 seconds, also for the manifest and a fetch that ignores its signal', async () => {
    vi.useFakeTimers()
    try {
      const fetch = vi.fn(() => new Promise<Response>(() => {}))
      const opening = failure(open(server.url, { fetch }))
      await vi.advanceTimersByTimeAsync(19_999)
      expect(fetch).toHaveBeenCalledTimes(1)
      await vi.advanceTimersByTimeAsync(1 + 250)
      expect(fetch).toHaveBeenCalledTimes(2)
      await vi.advanceTimersByTimeAsync(20_000 + 500 + 20_000)
      expect(fetch).toHaveBeenCalledTimes(3)
      expect((await opening).message).toContain('No data arrived for 20 seconds')
      expect(vi.getTimerCount()).toBe(0)
    } finally {
      vi.useRealTimers()
    }
  })
})

describe('damaged files', () => {
  const minutes = readFixture(JANUARY_MINUTES)

  async function readDamaged(damage: (bytes: Buffer) => void): Promise<Error> {
    const bytes = Buffer.from(minutes)
    damage(bytes)
    server.files.set(JANUARY_MINUTES, bytes)
    const market = await open(server.url)
    const { first, last } = market.info
    return failure(market.bars({ from: first, to: last, timeframe: '1m' }))
  }

  test.each<[string, (bytes: Buffer) => void]>([
    ['a missing closing mark', (bytes) => bytes.write('XXXX', bytes.length - 4)],
    ['a wrong footer length', (bytes) => bytes.writeUInt32LE(9_999_999, bytes.length - 8)],
    ['a footer of zeros', (bytes) => bytes.fill(0, bytes.length - 1392, bytes.length - 8)],
    ['a page header of zeros', (bytes) => bytes.fill(0, 4, 40)],
    ['a page of noise', (bytes) => bytes.fill(0xa5, 60, 8_000)],
  ])('%s', async (_, damage) => {
    const error = await readDamaged(damage)
    expect(error).toBeInstanceOf(CorruptFileError)
    expect(error).toMatchObject({ path: JANUARY_MINUTES })
    expect(error.message).toContain(JANUARY_MINUTES)
  })

  test('the message names the row group and column', async () => {
    const error = await readDamaged((bytes) => bytes.fill(0xff, 9_000, 12_000))
    expect(error.message).toMatch(/row group 0, column open: /)
  })

  test('a file that differs from its manifest entry', async () => {
    const changes: Record<string, (manifest: ReturnType<typeof fixtureManifest>) => void> = {
      decimals: (manifest) => {
        manifest.price_decimals = 4
      },
      rows: (manifest) => {
        manifest.levels[2].files[1].rows += 1
        manifest.levels[2].rows += 1
      },
      period: (manifest) => {
        manifest.levels[2].files[1].first += 60_000_000
      },
    }
    for (const [name, change] of Object.entries(changes)) {
      const manifest = fixtureManifest()
      change(manifest)
      server.setManifest(manifest)
      const market = await open(server.url)
      const error = await failure(market.bars({ ...morning, timeframe: '1m' }))
      expect(error, name).toBeInstanceOf(CorruptFileError)
    }
  })

  test('peek stays quiet about a damaged file and view reports it', async () => {
    // Two row groups in a small file: the first is fine, the second arrives but is broken.
    const market = await open(server.url)
    server.files.set(JANUARY_TRADES, Buffer.alloc(563_413))
    const request = { ...morning, width: 100 }
    expect(await failure(market.view(request))).toBeInstanceOf(CorruptFileError)
    expect(market.peek(request)).toBeNull()
  })
})
