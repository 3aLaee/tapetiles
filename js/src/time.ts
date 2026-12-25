import type { Time, TimeRange } from './types.js'

/** Largest time the layout allows, in microseconds. */
export const MAX_TIME = Number.MAX_SAFE_INTEGER

const UNITS = { s: 1e6, m: 60e6, h: 3_600e6, d: 86_400e6 } as const

/** Half-open range in whole microseconds. */
export interface Range {
  from: number
  to: number
}

/** Length of a timeframe such as `15m` in microseconds, or null when the text is not one. */
export function parseTimeframe(text: string): number | null {
  const match = /^([1-9][0-9]*)([smhd])$/.exec(text)
  if (!match) return null
  const step = Number(match[1]) * UNITS[match[2] as keyof typeof UNITS]
  return step <= MAX_TIME ? step : null
}

export function toTimeframe(text: string): number {
  const step = parseTimeframe(text)
  if (step === null) {
    throw new RangeError(`"${text}" is not a timeframe. Use a whole number of s, m, h or d`)
  }
  return step
}

export function toRange({ from, to }: TimeRange): Range {
  const range = { from: toMicros(from, 'from'), to: toMicros(to, 'to') }
  if (range.from > range.to) throw new RangeError('from is later than to')
  return range
}

/**
 * Rounds to the nearest microsecond. A stored time that went out as milliseconds
 * can be a fraction off when it comes back, and must still select the same trade.
 */
function toMicros(time: Time, name: string): number {
  const millis = Number(time)
  if (!Number.isFinite(millis)) throw new RangeError(`${name} is not a valid time`)
  // Multiplying the whole number at once is a microsecond off for some times after 2110.
  const whole = Math.floor(millis)
  const micros = whole * 1000 + Math.round((millis - whole) * 1000)
  return Math.min(Math.max(micros, 0), MAX_TIME)
}

export function toMillis(micros: number): number {
  return micros / 1000
}

/** Uses the remainder because dividing first can round up to the next step. */
export function floorTo(time: number, step: number): number {
  return time - (time % step)
}

/** Widens a range to whole steps, so that every bar touching it is complete. */
export function alignRange({ from, to }: Range, step: number): Range {
  if (from === to) return { from, to }
  const end = floorTo(to, step)
  return { from: floorTo(from, step), to: end === to ? to : end + step }
}
