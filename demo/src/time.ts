import { type Interval, spanOf } from './view/transform'

export const SECOND = 1_000
export const MINUTE = 60 * SECOND
export const HOUR = 60 * MINUTE
export const DAY = 24 * HOUR

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']

const pad = (value: number, length = 2): string => String(value).padStart(length, '0')

/** Splits a moment into a `Date` and the microseconds `Date` cannot hold. */
function split(time: number): { date: Date; micros: number } {
  const total = Math.round(time * 1_000)
  const micros = ((total % 1_000) + 1_000) % 1_000
  return { date: new Date((total - micros) / 1_000), micros }
}

export const monthName = (time: number): string => MONTHS[new Date(time).getUTCMonth()] as string

/** `20 Jan 2024` */
export function formatDate(time: number): string {
  const { date } = split(time)
  return `${date.getUTCDate()} ${monthName(date.getTime())} ${date.getUTCFullYear()}`
}

/** `2024-01-20` */
export const formatDay = (time: number): string => split(time).date.toISOString().slice(0, 10)

/** Digits after the second. `minute` leaves the seconds out. */
export type ClockPrecision = 'minute' | 0 | 1 | 2 | 3 | 6

/** `06:12`, `06:12:01` or `06:12:01.250` */
export function formatClock(time: number, precision: ClockPrecision): string {
  const { date, micros } = split(time)
  const minutes = `${pad(date.getUTCHours())}:${pad(date.getUTCMinutes())}`
  if (precision === 'minute') return minutes
  const seconds = `${minutes}:${pad(date.getUTCSeconds())}`
  if (precision === 0) return seconds
  const fraction = pad(date.getUTCMilliseconds(), 3) + pad(micros, 3)
  return `${seconds}.${fraction.slice(0, precision)}`
}

/** The coarsest clock that still tells the two ends of a view of this length apart. */
export function clockFor(span: number): ClockPrecision {
  if (span >= 10 * MINUTE) return 'minute'
  if (span >= 10 * SECOND) return 0
  return 3
}

/** `30 Dec 2023 to 3 Feb 2024` or `20 Jan 2024, 06:00 to 08:30` */
export function formatInterval(view: Interval): string {
  const span = spanOf(view)
  const [from, to] = [formatDate(view.from), formatDate(view.to)]
  if (span >= 4 * DAY) return `${from} to ${to}`
  const clock = clockFor(span)
  const [start, end] = [formatClock(view.from, clock), formatClock(view.to, clock)]
  return from === to ? `${from}, ${start} to ${end}` : `${from}, ${start} to ${to}, ${end}`
}

const UNITS = [
  [DAY, 'day'],
  [HOUR, 'hour'],
  [MINUTE, 'minute'],
  [SECOND, 'second'],
  [1, 'millisecond'],
] as const

/** `30 minutes`, in the largest unit that divides the length evenly. */
export function formatStep(step: number): string {
  for (const [size, name] of UNITS) {
    if (step % size === 0) {
      const count = step / size
      return `${count} ${name}${count === 1 ? '' : 's'}`
    }
  }
  return `${step} milliseconds`
}
