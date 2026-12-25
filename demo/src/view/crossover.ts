import { DAY, HOUR, MINUTE, SECOND } from '../time'

/**
 * How bars turn into trades. Everything here depends only on how densely trades sit on
 * screen, so the picture at a given zoom is the same whichever way the visitor got there.
 */

/** Trades per pixel at which dots start to appear, and at which candles are gone. */
const DOTS_START = 5
const DOTS_FULL = 0.6

/** Most trades to ask for. Above this the dots would only be a smear. */
export function tradeBudget(width: number): number {
  return Math.round(Math.min(Math.max(width * DOTS_START, 1_000), 10_000))
}

/** 0 shows candles only, 1 shows dots only, and the values between show both. */
export function dotShare(tradesPerPixel: number): number {
  if (tradesPerPixel <= 0) return 1
  const range = Math.log(DOTS_START / DOTS_FULL)
  const position = Math.min(Math.max(Math.log(DOTS_START / tradesPerPixel) / range, 0), 1)
  return position * position * (3 - 2 * position)
}

const SMALLEST_DOT = 1.1
const LARGEST_DOT = 18

/** Radius of a dot for a typical large trade. It grows as trades spread out. */
export function dotScale(tradesPerPixel: number): number {
  const spread = Math.log2(DOTS_START / Math.max(tradesPerPixel, 0.005)) / 10
  return 3 + 5 * Math.min(Math.max(spread, 0), 1)
}

/** Area follows quantity. The limits keep tiny trades visible and huge ones from covering others. */
export function dotRadius(quantity: number, reference: number, scale: number): number {
  const radius = reference > 0 ? scale * Math.sqrt(quantity / reference) : 0
  return Math.min(Math.max(radius, SMALLEST_DOT), LARGEST_DOT)
}

/** The nearest 1, 2 or 5 times a power of ten that is not above `value`. */
export function roundDown(value: number): number {
  if (value <= 0) return 0
  const power = 10 ** Math.floor(Math.log10(value))
  const lead = value / power
  return (lead >= 5 ? 5 : lead >= 2 ? 2 : 1) * power
}

const CANDLE_STEPS = [
  1,
  10,
  100,
  SECOND,
  10 * SECOND,
  MINUTE,
  5 * MINUTE,
  30 * MINUTE,
  4 * HOUR,
  DAY,
]
const NARROWEST_CANDLE = 4

/** The reader fits up to this many bars into each pixel of the width it is given. */
const READER_BARS_PER_PIXEL = 2

/** The width to ask the reader for, so that stored bars are wide enough to draw as candles. */
export function readerWidth(width: number): number {
  return Math.max(width / (READER_BARS_PER_PIXEL * NARROWEST_CANDLE), 1)
}

/** Length of the candles built from loaded trades. The steps match the stored levels. */
export function candleStep(msPerPixel: number): number {
  return CANDLE_STEPS.find((step) => step >= msPerPixel * NARROWEST_CANDLE) ?? DAY
}

const FOOTPRINT_STEPS: readonly (readonly [string, number])[] = [
  ['1m', MINUTE],
  ['2m', 2 * MINUTE],
  ['5m', 5 * MINUTE],
  ['10m', 10 * MINUTE],
  ['15m', 15 * MINUTE],
  ['30m', 30 * MINUTE],
  ['1h', HOUR],
  ['2h', 2 * HOUR],
  ['4h', 4 * HOUR],
  ['12h', 12 * HOUR],
  ['1d', DAY],
]
const FOOTPRINT_MIN_WIDTH = 84
const FOOTPRINT_MAX_WIDTH = 420

export type FootprintFit =
  | { readonly kind: 'fits'; readonly timeframe: string }
  | { readonly kind: 'zoom-in' }
  | { readonly kind: 'zoom-out' }

/** The shortest bars wide enough to read volume by price in, or which way to zoom for them. */
export function footprintFit(msPerPixel: number): FootprintFit {
  const found = FOOTPRINT_STEPS.find(([, step]) => step >= msPerPixel * FOOTPRINT_MIN_WIDTH)
  if (!found) return { kind: 'zoom-in' }
  const [timeframe, step] = found
  if (step > msPerPixel * FOOTPRINT_MAX_WIDTH) return { kind: 'zoom-out' }
  return { kind: 'fits', timeframe }
}

/** How many stored price bins to merge so that each row is at least `minHeight` pixels tall. */
export function binsPerRow(binHeight: number, minHeight: number): number {
  if (!(binHeight > 0)) return 1
  const wanted = minHeight / binHeight
  if (wanted <= 1) return 1
  const power = 10 ** Math.floor(Math.log10(wanted))
  return ([1, 2, 5, 10].find((lead) => lead * power >= wanted) ?? 10) * power
}
