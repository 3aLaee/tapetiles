import { describe, expect, it } from 'vitest'
import { formatHash, parseHash } from '../src/url-state'
import { limitsFor, spanOf } from '../src/view/transform'

const first = Date.UTC(2023, 11, 30)
const last = Date.UTC(2024, 1, 3)
const limits = limitsFor(first, last)

describe('writing the address', () => {
  it('is an ISO 8601 interval with no more digits than the zoom needs', () => {
    const from = Date.UTC(2024, 0, 20, 6, 30, 15, 250)
    expect(formatHash({ from, to: from + 3 * 86_400_000 })).toBe(
      '#2024-01-20T06:30Z/2024-01-23T06:30Z',
    )
    expect(formatHash({ from, to: from + 7_200_000 })).toBe(
      '#2024-01-20T06:30:15Z/2024-01-20T08:30:15Z',
    )
    expect(formatHash({ from, to: from + 60_000 })).toBe(
      '#2024-01-20T06:30:15.250Z/2024-01-20T06:31:15.250Z',
    )
  })

  it('names the right day when a view ends a hair before midnight', () => {
    const midnight = Date.UTC(2024, 0, 20)
    expect(formatHash({ from: midnight - 0.0003, to: midnight + 3 * 86_400_000 - 0.0003 })).toBe(
      '#2024-01-20T00:00Z/2024-01-23T00:00Z',
    )
  })

  it('leads back to nearly the same view at every zoom', () => {
    for (let span = 12; span < 30 * 86_400_000; span *= 2.3) {
      const from = Date.UTC(2024, 0, 2, 3, 4, 5, 678) + 0.123
      const view = { from, to: from + span }
      const back = parseHash(formatHash(view), limits)
      expect(back).not.toBeNull()
      // Within a pixel on a screen 1,200 pixels wide.
      expect(Math.abs((back?.from ?? 0) - view.from) / span).toBeLessThan(1 / 1_200)
      expect(Math.abs((back?.to ?? 0) - view.to) / span).toBeLessThan(1 / 1_200)
    }
  })
})

describe('reading the address', () => {
  it('reads a range typed by hand', () => {
    expect(parseHash('#2024-01-20T00:00Z/2024-01-21T00:00Z', limits)).toEqual({
      from: Date.UTC(2024, 0, 20),
      to: Date.UTC(2024, 0, 21),
    })
  })

  it('keeps microseconds', () => {
    const view = parseHash('#2024-01-20T06:00:00.000125Z/2024-01-20T06:00:00.020125Z', limits)
    expect((view?.from ?? 0) - Date.UTC(2024, 0, 20, 6)).toBeCloseTo(0.125, 3)
  })

  it.each([
    ['nothing', ''],
    ['an empty fragment', '#'],
    ['one time only', '#2024-01-20T00:00Z'],
    ['three times', '#2024-01-20T00:00Z/2024-01-21T00:00Z/2024-01-22T00:00Z'],
    ['times in the wrong order', '#2024-01-21T00:00Z/2024-01-20T00:00Z'],
    ['no length at all', '#2024-01-20T00:00Z/2024-01-20T00:00Z'],
    ['a day that does not exist', '#2024-02-30T00:00Z/2024-03-05T00:00Z'],
    ['a month that does not exist', '#2024-13-01T00:00Z/2024-14-01T00:00Z'],
    ['an hour that does not exist', '#2024-01-20T24:00Z/2024-01-21T00:00Z'],
    ['a local time', '#2024-01-20T00:00/2024-01-21T00:00'],
    ['another time zone', '#2024-01-20T00:00+02:00/2024-01-21T00:00+02:00'],
    ['plain numbers', '#1705708800000/1705795200000'],
    ['not a number', '#NaN/NaN'],
    ['infinity', '#-Infinity/Infinity'],
    ['markup', '#<img src=x onerror=alert(1)>/<b>'],
    ['a script address', '#javascript:alert(1)/2024-01-21T00:00Z'],
    ['escaped text', '#2024-01-20T00%3A00Z/2024-01-21T00:00Z'],
    ['digits of another script', '#\u0662\u0660\u0662\u0664-01-20T00:00Z/2024-01-21T00:00Z'],
    ['a line break', '#2024-01-20T00:00Z\n/2024-01-21T00:00Z'],
    ['a very long text', `#${'2024-01-20T00:00Z/'.repeat(50_000)}`],
    ['a range before the dataset', '#1999-01-01T00:00Z/1999-02-01T00:00Z'],
    ['a range after the dataset', '#2024-06-01T00:00Z/2024-07-01T00:00Z'],
  ])('ignores %s', (_, hash) => {
    expect(parseHash(hash, limits)).toBeNull()
  })

  it('shows the full history for a range wider than the dataset', () => {
    expect(parseHash('#0000-01-01T00:00Z/9999-12-31T00:00Z', limits)).toBe(limits.full)
  })

  it('widens a range that is too narrow to draw', () => {
    const view = parseHash('#2024-01-20T06:00:00.000001Z/2024-01-20T06:00:00.000002Z', limits)
    expect(view && spanOf(view)).toBeCloseTo(limits.minSpan, 3)
  })
})
