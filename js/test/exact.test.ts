import { afterAll, afterEach, beforeAll, describe, expect, test } from 'vitest'
import { type Market, open } from '../src/index.js'
import {
  barsIn,
  expectColumns,
  footprintIn,
  readTrades,
  type Trade,
  tradesIn,
} from './support/reference.js'
import { FixtureServer, fixtureManifest } from './support/server.js'

let server: FixtureServer
let market: Market
let trades: Trade[]
let first: bigint
let last: bigint
let everything: { from: number; to: number }

beforeAll(async () => {
  server = await FixtureServer.start()
  market = await open(server.url)
  trades = await readTrades()
  first = (trades[0] as Trade).ts
  last = (trades.at(-1) as Trade).ts
  everything = { from: market.info.first, to: market.info.end }
})

afterEach(() => server.reset())
afterAll(() => server.stop())

const millis = (micros: bigint) => Number(micros) / 1000

/** A repeatable source of numbers from 0 up to `below`. */
function randomSource(seed: number): (below: number) => number {
  let state = seed
  return (below) => {
    state = (Math.imul(state, 1_664_525) + 1_013_904_223) >>> 0
    return Math.floor((state / 2 ** 32) * below)
  }
}

describe('bars match the trades', () => {
  const stored = ['1s', '10s', '1m', '5m', '30m', '4h', '1d']
  const derived = ['3s', '90s', '7m', '15m', '60m', '13h', '2d', '7d']
  test.each([...stored, ...derived])('%s over the whole history', async (timeframe) => {
    const bars = await market.bars({ ...everything, timeframe, notional: true })
    expect(bars).toMatchObject({ kind: 'bars', timeframe })
    expectColumns(bars, barsIn(trades, timeframe, first, last + 1n))
  })

  test('a timeframe that no stored level divides is built from trades', async () => {
    const manifest = fixtureManifest()
    manifest.levels = manifest.levels.filter(({ step }: { step: number }) => step >= 60e6)
    server.setManifest(manifest)
    const coarse = await open(server.url)
    for (const timeframe of ['7s', '90s']) {
      const bars = await coarse.bars({ ...everything, timeframe, notional: true })
      expectColumns(bars, barsIn(trades, timeframe, first, last + 1n))
    }
    expect(server.dataHits.every(({ path }) => path.startsWith('trades/'))).toBe(true)
  })

  test('a range includes the running bar and returns whole bars at both ends', async () => {
    const next = randomSource(7)
    for (let round = 0; round < 40; round++) {
      const from = first + BigInt(next(Number(last - first)))
      const to = from + BigInt(next(3 * 86_400_000_000))
      const timeframe = ['1s', '1m', '7m', '15m', '4h', '3d'][next(6)] as string
      const bars = await market.bars({ from: millis(from), to: millis(to), timeframe })
      const { notional: _, ...expected } = barsIn(trades, timeframe, from, to)
      expectColumns(bars, expected)
    }
  })

  test('ranges without data give empty columns', async () => {
    const before = await market.bars({ from: 0, to: 1000, timeframe: '1m' })
    const after = await market.bars({ from: 2e12, to: 3e12, timeframe: '1m' })
    const nothing = await market.bars({
      from: everything.from,
      to: everything.from,
      timeframe: '1m',
    })
    for (const bars of [before, after, nothing]) {
      expect(bars.time).toHaveLength(0)
      expect(bars.notional).toBeUndefined()
    }
  })
})

describe('trades', () => {
  test('all of them, in order', async () => {
    const all = await market.trades({ ...everything, limit: 100_000 })
    expectColumns(all, tradesIn(trades, first, last + 1n))
  })

  test('edges that cut through trades sharing one time', async () => {
    const shared = trades
      .filter(({ ts }, index) => ts === trades[index - 1]?.ts && ts !== trades[index - 2]?.ts)
      .map(({ ts }) => ts)
    expect(shared.length).toBeGreaterThan(1000)
    const hour = 3_600_000_000n
    for (const ts of shared.filter((_, index) => index % 400 === 0)) {
      for (const offset of [-1n, 0n, 1n]) {
        const edge = ts + offset
        const after = await market.trades({ from: millis(edge), to: millis(edge + hour) })
        expectColumns(after, tradesIn(trades, edge, edge + hour))
        const before = await market.trades({ from: millis(edge - hour), to: millis(edge) })
        expectColumns(before, tradesIn(trades, edge - hour, edge))
      }
    }
  })

  test('a returned time selects the same trade again', async () => {
    const { time } = await market.trades({ ...everything, limit: 100_000 })
    const next = randomSource(3)
    for (let round = 0; round < 200; round++) {
      const at = time[next(time.length)] as number
      const found = await market.trades({ from: at, to: at + 0.001 })
      expect(new Set(found.time)).toEqual(new Set([at]))
    }
  })

  test('dates work like numbers', async () => {
    const from = new Date('2024-01-05T00:00:00Z')
    const to = new Date('2024-01-05T06:00:00Z')
    const byDate = await market.trades({ from, to })
    expect(byDate).toEqual(await market.trades({ from: from.getTime(), to: to.getTime() }))
    expect(byDate.time.length).toBeGreaterThan(0)
  })
})

describe('footprints match the trades', () => {
  test.each(['1m', '5m', '7m', '1h', '1d', '120s'])(
    '%s over the whole history',
    async (timeframe) => {
      const footprint = await market.footprint({ ...everything, timeframe })
      expect(footprint).toMatchObject({ kind: 'footprint', timeframe, binSize: 0.5 })
      expectColumns(footprint, footprintIn(trades, timeframe, first, last + 1n))
    },
  )

  test('random ranges', async () => {
    const next = randomSource(11)
    for (let round = 0; round < 25; round++) {
      const from = first + BigInt(next(Number(last - first)))
      const to = from + BigInt(next(86_400_000_000))
      const timeframe = ['1m', '7m', '1h'][next(3)] as string
      const footprint = await market.footprint({ from: millis(from), to: millis(to), timeframe })
      expectColumns(footprint, footprintIn(trades, timeframe, from, to))
    }
  })
})
