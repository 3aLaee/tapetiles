import { type MarketInfo, Side } from 'tapetiles'
import { at } from '../columns'
import type { Layer } from '../data/loader'
import { gapsIn, totals, volumeAt } from '../data/select'
import { formatCount, formatPrice, formatQuantity } from '../format'
import { gapTitle } from '../render/notes'
import type { Hit } from '../render/pointer'
import { formatClock, formatDate, formatInterval, formatStep } from '../time'
import type { Interval } from '../view/transform'

export type Units = Pick<MarketInfo, 'priceDecimals' | 'qtyDecimals' | 'base'>

/** Exact values as pairs of a name and a number. The first pair has no name. */
export type Reading = readonly (readonly [name: string, value: string])[]

const SIDE_NAMES = { [Side.Unknown]: 'Unknown', [Side.Buy]: 'Bought', [Side.Sell]: 'Sold' } as const

export function readingOf(hit: Hit, units: Units): Reading | null {
  const price = (value: number): string => formatPrice(value, units.priceDecimals)
  const quantity = (value: number): string =>
    `${formatQuantity(value, units.qtyDecimals)}${units.base ? ` ${units.base}` : ''}`

  switch (hit.kind) {
    case 'bar': {
      const { bars, index } = hit
      return [
        [
          '',
          `${formatInterval({ from: at(bars.time, index), to: at(bars.time, index) + bars.step })}`,
        ],
        ['Open', price(at(bars.open, index))],
        ['High', price(at(bars.high, index))],
        ['Low', price(at(bars.low, index))],
        ['Close', price(at(bars.close, index))],
        ['Volume', quantity(volumeAt(bars, index))],
        ['Trades', formatCount(at(bars.count, index))],
      ]
    }
    case 'trade': {
      const { trades, index } = hit
      const time = at(trades.time, index)
      const side = SIDE_NAMES[at(trades.side, index) as keyof typeof SIDE_NAMES]
      return [
        ['', `${formatDate(time)}, ${formatClock(time, 6)}`],
        [side === 'Unknown' ? 'Side unknown' : side, quantity(at(trades.qty, index))],
        ['Price', price(at(trades.price, index))],
      ]
    }
    case 'gap': {
      const { gap } = hit
      const range = `${gapTitle(gap)}, ${formatInterval(gap)}`
      return [['', gap.note ? `${range}. ${gap.note}` : range]]
    }
    case 'empty':
      return null
  }
}

/** What each mark on screen stands for. `dots` runs from 0, only candles, to 1, only trades. */
export function describeDetail(step: number, dots: number, footprint: boolean): string {
  if (footprint) return `Volume by price in bars of ${formatStep(step)}.`
  if (dots >= 1) return 'Each dot is one trade.'
  if (dots > 0) return `Candles of ${formatStep(step)} opening up into single trades.`
  return `Each candle is ${formatStep(step)}.`
}

/** The visible range in words, for people who cannot see the chart. */
export function summarise(layer: Layer, view: Interval, info: MarketInfo): string {
  const units = info.base ? ` ${info.base}` : ''
  const price = (value: number): string => formatPrice(value, info.priceDecimals)
  const sentences = [`${info.symbol}, ${formatInterval(view)} UTC.`]
  const found = totals(layer.data, view)
  if (found) {
    const { trades, open, close, high, low, volume } = found
    sentences.push(
      `${formatCount(trades)} ${trades === 1 ? 'trade' : 'trades'}, shown as ${
        layer.data.kind === 'bars' ? `candles of ${formatStep(layer.data.step)}` : 'single trades'
      }.`,
      `The price went from ${price(open)} to ${price(close)}, with a high of ${price(high)} and a low of ${price(low)}.`,
      `Volume ${formatQuantity(volume, info.qtyDecimals)}${units}.`,
    )
  } else {
    sentences.push('No trades in this range.')
  }
  for (const gap of gapsIn(info.gaps, view)) {
    sentences.push(`${gapTitle(gap)} ${formatInterval(gap)}${gap.note ? `: ${gap.note}` : ''}.`)
  }
  return sentences.join(' ')
}
