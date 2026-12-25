/** A stretch of time in milliseconds since 1970 UTC. `to` is not included. */
export interface Interval {
  readonly from: number
  readonly to: number
}

export interface Limits {
  /** The widest view allowed: the whole dataset with a small margin. */
  readonly full: Interval
  /** The narrowest view allowed, in milliseconds. */
  readonly minSpan: number
}

/** Finest useful zoom. Source times are whole microseconds, so 10 ms still separates them. */
export const MIN_SPAN = 10

const FULL_MARGIN = 0.02

export const spanOf = (view: Interval): number => view.to - view.from

/** Scales the span by `factor` and keeps the moment at `anchor` (0 left, 1 right) in place. */
export function zoomAround(view: Interval, factor: number, anchor: number): Interval {
  const fixed = view.from + anchor * spanOf(view)
  const span = spanOf(view) * factor
  const from = fixed - anchor * span
  return { from, to: from + span }
}

/** Moves the view by a share of its own span. Positive moves forward in time. */
export function panBy(view: Interval, share: number): Interval {
  const shift = spanOf(view) * share
  return { from: view.from + shift, to: view.to + shift }
}

export function padded(view: Interval, share: number): Interval {
  const margin = spanOf(view) * share
  return { from: view.from - margin, to: view.to + margin }
}

export function covers(outer: Interval, inner: Interval): boolean {
  return outer.from <= inner.from && outer.to >= inner.to
}

export function overlaps(a: Interval, b: Interval): boolean {
  return a.from < b.to && b.from < a.to
}

export function limitsFor(first: number, last: number): Limits {
  const span = Math.max(last - first, 1_000)
  const full = padded({ from: first, to: first + span }, FULL_MARGIN)
  return { full, minSpan: Math.min(MIN_SPAN, spanOf(full)) }
}

/**
 * Keeps a view inside the dataset. Close up, half a screen of empty space is allowed at each
 * end so the first and last trades can sit in the middle. The allowance shrinks to nothing as
 * the view reaches full width, which keeps the whole history pinned to the frame.
 */
export function clampView(view: Interval, limits: Limits): Interval {
  const { full, minSpan } = limits
  const widest = spanOf(full)
  if (spanOf(view) >= widest) return full
  const span = Math.max(spanOf(view), minSpan)
  const centre = (view.from + view.to) / 2
  const slack = span * 0.5 * (1 - span / widest)
  const from = Math.min(Math.max(centre - span / 2, full.from - slack), full.to + slack - span)
  return { from, to: from + span }
}

/**
 * Moves `view` part of the way to `target`. The span changes at an even rate on a log scale,
 * and whichever moment is at the same place on screen in both views stays there throughout.
 */
export function approach(view: Interval, target: Interval, share: number): Interval {
  const start = spanOf(view)
  const end = spanOf(target)
  const span = start * (end / start) ** share
  const moved = Math.abs(start - end) < start * 1e-9 ? share : (start - span) / (start - end)
  const from = view.from + (target.from - view.from) * moved
  return { from, to: from + span }
}
