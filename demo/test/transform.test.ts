import { describe, expect, it } from 'vitest'
import {
  approach,
  clampView,
  covers,
  type Interval,
  limitsFor,
  MIN_SPAN,
  overlaps,
  padded,
  panBy,
  spanOf,
  zoomAround,
} from '../src/view/transform'

const JANUARY = { from: Date.UTC(2024, 0, 1), to: Date.UTC(2024, 1, 1) }
const DAY = 86_400_000

/** Where a time falls in a view, from 0 at its start to 1 at its end. */
const shareAt = (view: Interval, time: number): number => (time - view.from) / spanOf(view)

describe('zoom around a point', () => {
  it.each([0, 0.2, 0.5, 0.93, 1])('keeps the moment at %f of the width in place', (anchor) => {
    const under = JANUARY.from + anchor * spanOf(JANUARY)
    for (const factor of [0.001, 0.5, 1, 1.7, 40]) {
      const zoomed = zoomAround(JANUARY, factor, anchor)
      expect(spanOf(zoomed) / spanOf(JANUARY)).toBeCloseTo(factor, 9)
      expect(shareAt(zoomed, under)).toBeCloseTo(anchor, 6)
    }
  })

  it('comes back to where it started after zooming in and out again', () => {
    const back = zoomAround(zoomAround(JANUARY, 0.25, 0.3), 4, 0.3)
    expect(back.from).toBeCloseTo(JANUARY.from, 1)
    expect(back.to).toBeCloseTo(JANUARY.to, 1)
  })
})

describe('moving part of the way to a target', () => {
  it('ends exactly at the target and starts exactly at the view', () => {
    const target = zoomAround(JANUARY, 0.1, 0.7)
    expect(approach(JANUARY, target, 0)).toEqual(JANUARY)
    const end = approach(JANUARY, target, 1)
    expect(end.from).toBeCloseTo(target.from, 1)
    expect(end.to).toBeCloseTo(target.to, 1)
  })

  it('keeps the zoom anchor still on every frame, not only at the end', () => {
    const target = zoomAround(JANUARY, 0.02, 0.7)
    const under = JANUARY.from + 0.7 * spanOf(JANUARY)
    for (const share of [0.1, 0.35, 0.5, 0.8, 0.99]) {
      const between = approach(JANUARY, target, share)
      expect(shareAt(between, under)).toBeCloseTo(0.7, 5)
    }
  })

  it('slides evenly when the span does not change', () => {
    const target = panBy(JANUARY, 0.5)
    const half = approach(JANUARY, target, 0.5)
    expect(half.from).toBeCloseTo(JANUARY.from + spanOf(JANUARY) / 4, 1)
    expect(spanOf(half)).toBeCloseTo(spanOf(JANUARY), 1)
  })
})

describe('limits', () => {
  const limits = limitsFor(JANUARY.from, JANUARY.to)

  it('gives the full view a margin of two percent', () => {
    expect(limits.full.from).toBeCloseTo(JANUARY.from - 0.02 * 31 * DAY, 3)
    expect(limits.full.to).toBeCloseTo(JANUARY.to + 0.02 * 31 * DAY, 3)
  })

  it('returns the very same full view when asked for more than everything', () => {
    expect(clampView(padded(JANUARY, 5), limits)).toBe(limits.full)
  })

  it('leaves a view inside the dataset alone', () => {
    const view = { from: Date.UTC(2024, 0, 10), to: Date.UTC(2024, 0, 12) }
    expect(clampView(view, limits)).toEqual(view)
  })

  it('lets the first trade reach the middle of the screen close up, and no further', () => {
    const view = clampView({ from: JANUARY.from - 40 * DAY, to: JANUARY.from - 39 * DAY }, limits)
    const middle = (view.from + view.to) / 2
    expect(spanOf(view)).toBeCloseTo(DAY, 3)
    expect(view.to).toBeGreaterThan(limits.full.from)
    expect(middle).toBeGreaterThanOrEqual(limits.full.from)
  })

  it('stops zooming in at the narrowest span and keeps the centre', () => {
    const centre = Date.UTC(2024, 0, 15)
    const view = clampView({ from: centre - 0.01, to: centre + 0.01 }, limits)
    expect(spanOf(view)).toBeCloseTo(MIN_SPAN, 3)
    expect((view.from + view.to) / 2).toBeCloseTo(centre, 2)
  })

  it('copes with a dataset that holds a single moment', () => {
    const single = limitsFor(JANUARY.from, JANUARY.from)
    expect(spanOf(single.full)).toBeGreaterThan(0)
    expect(single.minSpan).toBeLessThanOrEqual(spanOf(single.full))
    expect(Number.isFinite(clampView(JANUARY, single).from)).toBe(true)
  })

  it('never leaves the allowed area, wherever it is sent', () => {
    const { full } = limits
    for (const span of [MIN_SPAN, 1_000, DAY, 10 * DAY, 31 * DAY]) {
      for (const from of [0, full.from - DAY, full.from, full.to - 1, full.to + 90 * DAY]) {
        const view = clampView({ from, to: from + span }, limits)
        expect(view.from).toBeGreaterThanOrEqual(full.from - span / 2 - 0.01)
        expect(view.to).toBeLessThanOrEqual(full.to + span / 2 + 0.01)
      }
    }
  })
})

describe('intervals', () => {
  it('treats the end as not included', () => {
    expect(overlaps({ from: 0, to: 10 }, { from: 10, to: 20 })).toBe(false)
    expect(overlaps({ from: 0, to: 11 }, { from: 10, to: 20 })).toBe(true)
    expect(covers({ from: 0, to: 10 }, { from: 0, to: 10 })).toBe(true)
    expect(covers({ from: 0, to: 10 }, { from: 5, to: 11 })).toBe(false)
  })
})
