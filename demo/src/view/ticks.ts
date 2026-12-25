import { DAY, formatClock, formatDate, HOUR, MINUTE, monthName, SECOND } from '../time'
import { type Interval, spanOf } from './transform'

/** A spacing of ticks: a fixed length, or whole months for calendar steps. */
type Step = { readonly length: number } | { readonly months: number }

export interface TimeTick {
  readonly time: number
  readonly label: string
  /** The label names a day or year that begins here. */
  readonly begins: boolean
}

/** One stretch of the graduated border. Neighbours alternate between dark and light. */
export interface Graduation {
  readonly from: number
  readonly to: number
  readonly dark: boolean
}

export interface TimeScale {
  readonly ticks: TimeTick[]
  readonly graduations: Graduation[]
}

const AVERAGE_MONTH = 30.436875 * DAY
/** 1 January 1970 was a Thursday, so weeks that start on Monday are offset by four days. */
const FIRST_MONDAY = 4 * DAY

const length = (value: number): Step => ({ length: value })
const months = (value: number): Step => ({ months: value })

/** Label spacing paired with the graduation that divides it, finest first. */
const TIME_STEPS: readonly (readonly [Step, Step])[] = [
  [length(1), length(0.2)],
  [length(2), length(0.5)],
  [length(5), length(1)],
  [length(10), length(2)],
  [length(20), length(5)],
  [length(50), length(10)],
  [length(100), length(20)],
  [length(200), length(50)],
  [length(500), length(100)],
  [length(SECOND), length(200)],
  [length(2 * SECOND), length(500)],
  [length(5 * SECOND), length(SECOND)],
  [length(10 * SECOND), length(2 * SECOND)],
  [length(15 * SECOND), length(5 * SECOND)],
  [length(30 * SECOND), length(10 * SECOND)],
  [length(MINUTE), length(10 * SECOND)],
  [length(2 * MINUTE), length(30 * SECOND)],
  [length(5 * MINUTE), length(MINUTE)],
  [length(10 * MINUTE), length(2 * MINUTE)],
  [length(15 * MINUTE), length(5 * MINUTE)],
  [length(30 * MINUTE), length(10 * MINUTE)],
  [length(HOUR), length(15 * MINUTE)],
  [length(2 * HOUR), length(30 * MINUTE)],
  [length(3 * HOUR), length(HOUR)],
  [length(6 * HOUR), length(2 * HOUR)],
  [length(12 * HOUR), length(3 * HOUR)],
  [length(DAY), length(6 * HOUR)],
  [length(2 * DAY), length(12 * HOUR)],
  [length(7 * DAY), length(DAY)],
  [months(1), months(1)],
  [months(3), months(1)],
  [months(6), months(1)],
  [months(12), months(3)],
  [months(24), months(6)],
  [months(60), months(12)],
  [months(120), months(24)],
]

const approximate = (step: Step): number =>
  'length' in step ? step.length : step.months * AVERAGE_MONTH

/** Number of whole steps before `time`, counted from a fixed origin so it never depends on the view. */
function indexOf(step: Step, time: number): number {
  if ('length' in step) return Math.floor((time - originOf(step.length)) / step.length)
  const date = new Date(time)
  return Math.floor((date.getUTCFullYear() * 12 + date.getUTCMonth()) / step.months)
}

function timeOf(step: Step, index: number): number {
  if ('length' in step) return originOf(step.length) + index * step.length
  const month = index * step.months
  return Date.UTC(Math.floor(month / 12), month % 12)
}

const originOf = (stepLength: number): number => (stepLength === 7 * DAY ? FIRST_MONDAY : 0)

function labelOf(time: number, step: Step): TimeTick {
  const date = new Date(time)
  const startsYear = date.getUTCMonth() === 0 && date.getUTCDate() === 1 && time % DAY === 0
  if ('months' in step) {
    const label = startsYear ? String(date.getUTCFullYear()) : monthName(time)
    return { time, label, begins: startsYear }
  }
  if (step.length >= DAY) {
    const label = startsYear ? formatDate(time) : formatDate(time).slice(0, -5)
    return { time, label, begins: startsYear }
  }
  if (time % DAY === 0) return { time, label: formatDate(time).slice(0, -5), begins: true }
  const clock =
    step.length >= MINUTE ? 'minute' : step.length >= SECOND ? 0 : step.length >= 100 ? 1 : 3
  return { time, label: formatClock(time, clock), begins: false }
}

/** Several times more than the widest screen has room for. */
const MOST_MARKS = 1_000

/**
 * Whole numbers from `first` on, for as long as they are `inside`. Counting how many there are,
 * and not up to a last one, ends even where adding 1 to a large number no longer changes it.
 */
function indexesFrom(first: number, inside: (index: number) => boolean): number[] {
  const indexes: number[] = []
  while (indexes.length < MOST_MARKS && inside(first + indexes.length)) {
    indexes.push(first + indexes.length)
  }
  return indexes
}

export function timeScale(view: Interval, width: number, minGap: number): TimeScale {
  const perPixel = spanOf(view) / width
  const fitting = TIME_STEPS.find(([step]) => approximate(step) >= perPixel * minGap)
  const [step, fine] = fitting ?? (TIME_STEPS.at(-1) as readonly [Step, Step])

  const indexesOf = (spacing: Step): number[] =>
    indexesFrom(indexOf(spacing, view.from), (index) => timeOf(spacing, index) < view.to)

  const ticks = indexesOf(step)
    .map((index) => timeOf(step, index))
    .filter((time) => time >= view.from)
    .map((time) => labelOf(time, step))
  const graduations = indexesOf(fine).map((index) => ({
    from: timeOf(fine, index),
    to: timeOf(fine, index + 1),
    dark: index % 2 === 0,
  }))
  return { ticks, graduations }
}

export interface PriceScale {
  readonly ticks: number[]
  readonly graduations: Graduation[]
  /** Decimals needed to write every tick exactly. */
  readonly decimals: number
}

export const NO_PRICES: PriceScale = { ticks: [], graduations: [], decimals: 0 }

/**
 * Ticks at 1, 2 or 5 times a power of ten, never finer than the smallest price step. There are
 * none for an empty range, or for steps too fine for a double to tell apart at these prices.
 */
export function priceScale(
  low: number,
  high: number,
  height: number,
  minGap: number,
  priceDecimals: number,
): PriceScale {
  const wanted = ((high - low) / height) * minGap
  let exponent = Math.max(Math.floor(Math.log10(wanted)), -priceDecimals)
  let factor = [1, 2, 5].find((candidate) => candidate * 10 ** exponent >= wanted)
  if (factor === undefined) {
    factor = 1
    exponent += 1
  }
  const decimals = Math.max(0, -exponent)
  // Dividing by a whole power of ten keeps 0.3 as 0.3, where multiplying by 0.1 would not.
  const valueAt = (units: number): number =>
    exponent < 0 ? units / 10 ** -exponent : units * 10 ** exponent
  const step = valueAt(factor)
  const fine = step / (factor === 2 ? 4 : 5)
  if (!(high > low) || high / fine > Number.MAX_SAFE_INTEGER) return NO_PRICES

  // The margin below cheap prices can reach under 0, where no price exists.
  const first = Math.max(Math.ceil(low / step), 0)
  const priceOf = (index: number): number => valueAt(index * factor)
  const ticks = indexesFrom(first, (index) => priceOf(index) <= high).map(priceOf)
  const graduations = indexesFrom(Math.floor(low / fine), (index) => index * fine < high).map(
    (index) => ({ from: index * fine, to: (index + 1) * fine, dark: index % 2 === 0 }),
  )
  return { ticks, graduations, decimals }
}
