import type { Bars, Footprint, Trades } from 'tapetiles'
import { barsFromTrades } from '../data/aggregate'
import type { Layer } from '../data/loader'
import {
  type Extent,
  joinExtents,
  largestVolume,
  priceExtent,
  quantile,
  tradeDensity,
} from '../data/select'
import { candleStep, dotScale, dotShare, roundDown } from '../view/crossover'
import { easeShare } from '../view/motion'
import { type Interval, spanOf } from '../view/transform'

/** One level of detail, ready to draw. */
export interface Picture {
  readonly candles: Bars
  readonly trades: Trades | null
  readonly cells: Footprint | null
  readonly range: Interval
  /** 0 for candles only, 1 for dots only. */
  readonly dots: number
  readonly dotReference: number
  readonly dotScale: number
}

export interface Scene {
  /** The price range on screen, or null before the first data arrives. */
  readonly prices: Extent | null
  readonly volumePeak: number
  /** Coarser data for the parts `current` does not cover. */
  readonly under: Picture | null
  readonly current: Picture | null
  /** The level being replaced, while it fades out. */
  readonly previous: Picture | null
  /** Progress of that change, from 0 to 1. */
  readonly swap: number
  /** 1 when the data is the final answer, less while it is a stand-in. */
  readonly solidity: number
  /** Another frame is needed to finish easing. */
  readonly settling: boolean
}

export interface Inputs {
  readonly view: Interval
  readonly width: number
  readonly main: Layer | null
  readonly under: Layer | null
  readonly final: boolean
  /** Milliseconds since the previous frame, or null to skip all easing. */
  readonly elapsed: number | null
  /** Smallest difference between two prices. */
  readonly priceStep: number
}

const SCALE_TIME = 85
const SOLID_TIME = 110
const SWAP_TIME = 170
const HEADROOM = 0.07
/**
 * Least margin as a share of the price. Two steps of a token with 18 decimals are too little for
 * a double to add to its price, so a price that does not move would leave no range to draw in.
 */
const LEAST_HEADROOM = 1e-7
const REFERENCE_QUANTILE = 0.95

interface Prepared {
  readonly reference: number
  readonly candles: Map<number, Bars>
}

/** Turns loaded data into something to draw, and eases every change that would otherwise jump. */
export class Compositor {
  readonly #prepared = new WeakMap<Trades, Prepared>()
  #prices: Extent | null = null
  #volumePeak = 0
  #solidity = 0
  #dots = 0
  #current: Picture | null = null
  #previous: Picture | null = null
  #swap = 1

  compose(inputs: Inputs): Scene {
    const { view, width, elapsed } = inputs
    const current = inputs.main ? this.#picture(inputs.main, view, width) : null
    const under = inputs.under ? this.#picture(inputs.under, view, width) : null
    const ease = (time: number): number => (elapsed === null ? 1 : easeShare(elapsed, time))

    const wanted = current?.dots ?? 0
    this.#dots = settle(this.#dots, wanted, ease(SCALE_TIME), 0.01)
    this.#trackSwap(current, elapsed)

    const extent = joinExtents(
      current ? priceExtent(current.candles, view) : null,
      under ? priceExtent(under.candles, view) : null,
    )
    const target = extent ? withHeadroom(extent, inputs.priceStep) : this.#prices
    if (target) this.#prices = easeExtent(this.#prices ?? target, target, ease(SCALE_TIME))

    const largest = Math.max(
      current ? largestVolume(current.candles, view) : 0,
      under ? largestVolume(under.candles, view) : 0,
    )
    // Without trades in view the scale stays as it was. Easing it to 0 would never arrive.
    const peak = largest || this.#volumePeak
    const from = this.#volumePeak || peak
    this.#volumePeak = settle(from, peak, ease(SCALE_TIME), peak * 0.002)
    this.#solidity = settle(this.#solidity, inputs.final ? 1 : 0, ease(SOLID_TIME), 0.01)

    const prices = this.#prices
    return {
      prices,
      volumePeak: this.#volumePeak,
      under,
      current: current && { ...current, dots: this.#dots },
      previous: this.#swap < 1 ? this.#previous : null,
      swap: this.#swap,
      solidity: this.#solidity,
      settling:
        this.#swap < 1 ||
        this.#dots !== wanted ||
        this.#volumePeak !== peak ||
        this.#solidity !== (inputs.final ? 1 : 0) ||
        prices?.low !== target?.low ||
        prices?.high !== target?.high,
    }
  }

  #trackSwap(current: Picture | null, elapsed: number | null): void {
    const last = this.#current
    this.#current = current
    const changed =
      last &&
      current &&
      (last.candles.step !== current.candles.step || !last.cells !== !current.cells)
    if (changed) {
      this.#previous = last
      this.#swap = 0
    } else {
      this.#swap = Math.min(this.#swap + (elapsed ?? SWAP_TIME) / SWAP_TIME, 1)
    }
    if (elapsed === null) this.#swap = 1
    if (this.#swap === 1) this.#previous = null
  }

  #picture(layer: Layer, view: Interval, width: number): Picture {
    const { data, cells, range } = layer
    if (data.kind === 'bars') {
      return { candles: data, trades: null, cells, range, dots: 0, dotReference: 0, dotScale: 0 }
    }
    const density = tradeDensity(data, view, width)
    const { reference, candles } = this.#prepare(data)
    const step = candleStep(spanOf(view) / width)
    let bars = candles.get(step)
    if (!bars) {
      bars = barsFromTrades(data, step)
      candles.set(step, bars)
    }
    return {
      candles: bars,
      trades: data,
      cells,
      range,
      dots: dotShare(density),
      dotReference: reference,
      dotScale: dotScale(density),
    }
  }

  #prepare(trades: Trades): Prepared {
    let prepared = this.#prepared.get(trades)
    if (!prepared) {
      // A round number keeps dot sizes the same when a pan brings in slightly different trades.
      const reference = roundDown(quantile(trades.qty, REFERENCE_QUANTILE))
      prepared = { reference, candles: new Map() }
      this.#prepared.set(trades, prepared)
    }
    return prepared
  }
}

function settle(value: number, target: number, share: number, close: number): number {
  const next = value + (target - value) * share
  return Math.abs(target - next) <= close ? target : next
}

function easeExtent(value: Extent, target: Extent, share: number): Extent {
  const close = (target.high - target.low) * 0.001
  return {
    low: settle(value.low, target.low, share, close),
    high: settle(value.high, target.high, share, close),
  }
}

function withHeadroom({ low, high }: Extent, priceStep: number): Extent {
  const margin = Math.max((high - low) * HEADROOM, priceStep * 2, high * LEAST_HEADROOM)
  return { low: low - margin, high: high + margin }
}
