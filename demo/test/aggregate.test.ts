import { type Footprint, Side } from 'tapetiles'
import { describe, expect, it } from 'vitest'
import { barsFromTrades, mergeBins } from '../src/data/aggregate'
import { randomFrom, type TradeRow, tradesOf } from './data'

describe('candles from trades', () => {
  it('matches bars worked out by hand', () => {
    const bars = barsFromTrades(
      tradesOf([
        [1_000, 10, 1, Side.Buy],
        [1_400, 12, 2, Side.Sell],
        [1_999, 9, 3, Side.Buy],
        [3_000, 9.5, 4, Side.Unknown],
      ]),
      1_000,
    )
    expect(bars.step).toBe(1_000)
    expect([...bars.time]).toEqual([1_000, 3_000])
    expect([...bars.open]).toEqual([10, 9.5])
    expect([...bars.high]).toEqual([12, 9.5])
    expect([...bars.low]).toEqual([9, 9.5])
    expect([...bars.close]).toEqual([9, 9.5])
    expect([...bars.volumeBuy]).toEqual([4, 0])
    expect([...bars.volumeSell]).toEqual([2, 0])
    expect([...bars.volumeUnknown]).toEqual([0, 4])
    expect([...bars.count]).toEqual([3, 1])
  })

  it('matches grouping the trades first and summing each group', () => {
    const random = randomFrom(11)
    const rows: TradeRow[] = []
    for (
      let time = 1_704_000_000_000;
      rows.length < 2_000;
      time += Math.floor(random() ** 4 * 9_000)
    ) {
      rows.push([
        time,
        Math.round(random() * 500),
        Math.ceil(random() * 20),
        Math.floor(random() * 3),
      ])
    }
    const groups = new Map<number, TradeRow[]>()
    for (const row of rows) {
      const start = row[0] - (row[0] % 5_000)
      groups.set(start, [...(groups.get(start) ?? []), row])
    }
    const bars = barsFromTrades(tradesOf(rows), 5_000)
    expect(bars.time.length).toBe(groups.size)
    let index = 0
    for (const [start, group] of groups) {
      const prices = group.map((row) => row[1])
      const volume = (side: number): number =>
        group.filter((row) => row[3] === side).reduce((sum, row) => sum + row[2], 0)
      expect({
        time: bars.time[index],
        prices: [bars.open[index], bars.high[index], bars.low[index], bars.close[index]],
        volumes: [bars.volumeBuy[index], bars.volumeSell[index], bars.volumeUnknown[index]],
        count: bars.count[index],
      }).toEqual({
        time: start,
        prices: [prices[0], Math.max(...prices), Math.min(...prices), prices.at(-1)],
        volumes: [volume(Side.Buy), volume(Side.Sell), volume(Side.Unknown)],
        count: group.length,
      })
      index++
    }
  })

  it('makes no bars from no trades', () => {
    expect(barsFromTrades(tradesOf([]), 1_000).time.length).toBe(0)
  })
})

describe('merging price bins', () => {
  const cells: Footprint = {
    kind: 'footprint',
    timeframe: '1m',
    step: 60_000,
    binSize: 0.1,
    time: Float64Array.of(0, 0, 0, 60_000),
    price: Float64Array.of(0.3, 0.4, 0.5, 0.5),
    volumeBuy: Float64Array.of(1, 2, 4, 8),
    volumeSell: Float64Array.of(1, 1, 1, 1),
    volumeUnknown: Float64Array.of(0, 0, 1, 0),
    count: Float64Array.of(1, 1, 1, 1),
  }

  it('groups bins by whole multiples and never across bars', () => {
    const rows = mergeBins(cells, 5)
    expect(rows.map(({ time, buy, sell, unknown }) => [time, buy, sell, unknown])).toEqual([
      [0, 3, 2, 0],
      [0, 4, 1, 1],
      [60_000, 8, 1, 0],
    ])
    expect(rows.map((row) => Number(row.price.toFixed(6)))).toEqual([0, 0.5, 0.5])
  })

  it('keeps every bin apart when there is nothing to merge', () => {
    // 0.3 / 0.1 is 2.9999999999999996, which must still count as bin 3.
    expect(mergeBins(cells, 1).map((row) => Number(row.price.toFixed(6)))).toEqual([
      0.3, 0.4, 0.5, 0.5,
    ])
  })
})
