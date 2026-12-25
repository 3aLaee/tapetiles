import { describe, expect, test } from 'vitest'
import { BarBuilder, FootprintBuilder } from '../src/builders.js'
import { Int64Column, Scale, Sum64, Sum128, WORDS_128 } from '../src/integers.js'
import { decimal } from './support/reference.js'

const EDGES = [
  0n,
  1n,
  -1n,
  2n ** 31n,
  2n ** 32n - 1n,
  2n ** 32n,
  -(2n ** 32n),
  -(2n ** 32n) - 1n,
  2n ** 53n - 1n,
  2n ** 53n,
  2n ** 53n + 1n,
  -(2n ** 53n) - 1n,
  123_456_789_012_345_678n,
  -123_456_789_012_345_678n,
  10n ** 18n - 1n,
  -(10n ** 18n) + 1n,
]

const column = (...values: bigint[]) => new Int64Column(BigInt64Array.from(values))

/** Splits 128-bit values the way the Parquet decoder does. */
function words(...values: bigint[]): Uint32Array {
  return Uint32Array.from(
    values.flatMap((value) =>
      [96n, 64n, 32n, 0n].map((shift) => Number((value >> shift) & 0xffff_ffffn)),
    ),
  )
}

describe('Int64Column', () => {
  const edges = column(...EDGES)

  test.each([0, 2, 8, 18])('converts to the nearest double with %i decimals', (decimals) => {
    const scale = new Scale(decimals)
    EDGES.forEach((value, index) => {
      expect(edges.scaled(index, scale) + 0, `${value}`).toBe(decimal(value, decimals) + 0)
    })
  })

  test('compares and identifies values that share a double', () => {
    EDGES.forEach((left, a) => {
      expect(BigInt(edges.exact(a))).toBe(left)
      EDGES.forEach((right, b) => {
        const order = Math.sign(edges.compare(a, edges, b))
        expect(order, `${left} and ${right}`).toBe(left < right ? -1 : left > right ? 1 : 0)
      })
    })
  })

  test('reads a view into a larger buffer', () => {
    const values = BigInt64Array.from([1n, 2n, 3n]).subarray(1)
    expect(new Int64Column(values).number(0)).toBe(2)
  })

  test('finds the first of equal values', () => {
    const sorted = column(1n, 5n, 5n, 5n, 9n)
    expect([0, 1, 2, 5, 6, 10].map((target) => sorted.lowerBound(target))).toEqual([
      0, 0, 1, 1, 4, 5,
    ])
  })
})

describe('running totals', () => {
  test('64-bit totals stay exact past 2^53 and past 2^32 in the low half', () => {
    const values = [2n ** 53n - 1n, 2n ** 32n - 1n, 999_999_999_999_999_999n, 1n, -5n]
    const sum = new Sum64()
    let expected = 0n
    values.forEach((value, index) => {
      sum.add(column(...values), index)
      expected += value
      expect(sum.scaled(new Scale(6))).toBe(decimal(expected, 6))
    })
    sum.reset()
    expect(sum.scaled(new Scale(6))).toBe(0)
  })

  test('64-bit totals carry after millions of additions', () => {
    const largest = 2n ** 32n - 1n
    const rows = 2 ** 21 + 3
    const source = column(largest)
    const sum = new Sum64()
    for (let row = 0; row < rows; row++) sum.add(source, 0)
    expect(sum.scaled(new Scale(0))).toBe(Number(largest * BigInt(rows)))
  })

  test('128-bit totals', () => {
    const values = [10n ** 37n, 2n ** 96n - 1n, 2n ** 64n - 1n, 2n ** 32n - 1n, 7n]
    const sum = new Sum128()
    values.forEach((_, index) => void sum.add(words(...values), index))
    const total = values.reduce((a, b) => a + b)
    expect(sum.scaled(new Scale(24))).toBe(decimal(total, 24))
    expect(sum.scaled(new Scale(36))).toBe(decimal(total, 36))
  })

  test('128-bit totals carry after millions of additions', () => {
    const largest = 2n ** 64n - 1n
    const rows = 2 ** 21 + 3
    const source = words(largest)
    const sum = new Sum128()
    for (let row = 0; row < rows; row++) sum.add(source, 0)
    expect(source).toHaveLength(WORDS_128)
    expect(sum.scaled(new Scale(8))).toBe(decimal(largest * BigInt(rows), 8))
  })

  test('products of prices and quantities beyond 2^53', () => {
    const prices = [6_012_345n, 999_999_999_999_999_999n, 3n]
    const quantities = [150_000_000_001n, 999_999_999_999_999_999n, 5n]
    const sum = new Sum128()
    let total = 0n
    prices.forEach((price, index) => {
      sum.addProduct(column(...prices), column(...quantities), index)
      total += price * (quantities[index] as bigint)
      expect(sum.scaled(new Scale(10))).toBe(decimal(total, 10))
    })
  })
})

describe('builders with values beyond 2^53', () => {
  const big = 900_000_000_000_000_000n
  const scales = { price: new Scale(8), qty: new Scale(8), notional: new Scale(16) }
  const range = { from: 0, to: 120e6 }
  const ts = column(0n, 60_000_000n)
  const volumes = {
    volumeBuy: column(big + 1n, big + 2n),
    volumeSell: column(0n, 1n),
    volumeUnknown: column(1n, 1n),
    count: column(3n, 4n),
  }

  test('bars keep the exact highest and lowest price', () => {
    const rows = {
      ts,
      open: column(big + 1n, big + 2n),
      high: column(big + 2n, big + 3n),
      low: column(big + 1n, big),
      close: column(big + 1n, big + 1n),
      ...volumes,
    }
    const builder = new BarBuilder('2m', 120e6, range, scales, true)
    builder.addBars(rows, words(10n ** 30n, 1n))
    expect(builder.finish()).toEqual({
      kind: 'bars',
      timeframe: '2m',
      step: 120_000,
      time: Float64Array.of(0),
      open: Float64Array.of(decimal(big + 1n, 8)),
      high: Float64Array.of(decimal(big + 3n, 8)),
      low: Float64Array.of(decimal(big, 8)),
      close: Float64Array.of(decimal(big + 1n, 8)),
      volumeBuy: Float64Array.of(decimal(2n * big + 3n, 8)),
      volumeSell: Float64Array.of(1e-8),
      volumeUnknown: Float64Array.of(2e-8),
      count: Float64Array.of(7),
      notional: Float64Array.of(decimal(10n ** 30n + 1n, 16)),
    })
  })

  test('footprints keep neighbouring prices apart and in order', () => {
    const rows = { ts, price: column(big + 1n, big), ...volumes }
    const builder = new FootprintBuilder('2m', 120e6, 1, range, scales)
    builder.add(rows)
    const { price, count } = builder.finish()
    expect([...price]).toEqual([decimal(big, 8), decimal(big + 1n, 8)])
    expect([...count]).toEqual([4, 3])
  })

  test('long answers keep every row, and hold no more memory than they need', () => {
    const size = 5_000
    const every = (value: (row: number) => number) =>
      column(...Array.from({ length: size }, (_, row) => BigInt(value(row))))
    const index = Array.from({ length: size }, (_, row) => row)
    const wide = { from: 0, to: size * 60e6 }
    const whole = { price: new Scale(0), qty: new Scale(0), notional: new Scale(0) }
    const row = every((at) => at)
    const totals = { volumeBuy: row, volumeSell: row, volumeUnknown: row, count: row }

    const minutes = every((at) => at * 60e6)
    const bars = new BarBuilder('1m', 60e6, wide, whole, false)
    bars.addBars({ ts: minutes, open: row, high: row, low: row, close: row, ...totals })
    // Every cell in one bar, so that they all arrive at once.
    const cells = new FootprintBuilder('1m', 60e6, 1, wide, whole)
    cells.add({ ts: every(() => 0), price: row, ...totals })

    const { time, close, count } = bars.finish()
    expect([...time]).toEqual(index.map((at) => at * 60_000))
    expect([...close]).toEqual(index)
    expect([...count]).toEqual(index)
    const footprint = cells.finish()
    expect([...footprint.price]).toEqual(index)
    expect([...footprint.volumeSell]).toEqual(index)
    for (const { buffer } of [time, close, footprint.price])
      expect(buffer.byteLength).toBe(size * 8)
  })
})
