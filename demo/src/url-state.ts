import { type ClockPrecision, DAY, formatClock, formatDay, HOUR, SECOND } from './time'
import { clampView, type Interval, type Limits, overlaps, spanOf } from './view/transform'

/**
 * The visible range lives in the address as an ISO 8601 interval, for example
 * `#2024-01-20T00:00Z/2024-01-21T00:00Z`, so a person can read and edit it.
 */

const INSTANT = /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2})(?::(\d{2})(?:\.(\d{1,6}))?)?Z$/
const LONGEST_HASH = 80

export function formatHash(view: Interval): string {
  const precision = precisionFor(spanOf(view))
  const instant = (time: number): string => {
    return `${formatDay(time)}T${formatClock(time, precision)}Z`
  }
  return `#${instant(view.from)}/${instant(view.to)}`
}

/** Enough digits to land within a pixel or so of the original view, and no more. */
function precisionFor(span: number): ClockPrecision {
  if (span >= 2 * DAY) return 'minute'
  if (span >= HOUR) return 0
  return span >= 10 * SECOND ? 3 : 6
}

/** Reads a range from the address. Anything malformed or outside the dataset gives null. */
export function parseHash(hash: string, limits: Limits): Interval | null {
  if (hash.length > LONGEST_HASH) return null
  const parts = hash.replace(/^#/, '').split('/')
  if (parts.length !== 2) return null
  const [from, to] = parts.map(parseInstant) as [number | null, number | null]
  if (from === null || to === null || to <= from) return null
  const view = { from, to }
  return overlaps(view, limits.full) ? clampView(view, limits) : null
}

function parseInstant(value: string): number | null {
  const match = INSTANT.exec(value)
  if (!match) return null
  const whole = `${match[1]}:${match[2] ?? '00'}.000Z`
  const time = Date.parse(whole)
  // Some engines roll 30 February over into March. Writing the date back exposes that.
  if (Number.isNaN(time) || new Date(time).toISOString() !== whole) return null
  return time + Number((match[3] ?? '').padEnd(6, '0')) / 1_000
}
