import type { Bars } from './types.js'

/** The part of `Bars` that places them on a chart. */
export type BarTimes = Pick<Bars, 'time' | 'step'>

/*
 * A chart gives every bar the same width and leaves out periods without trades. Bar `i`
 * covers positions `i` to `i + 1`, and the time between two bars takes no room at all. The
 * same stretch of trading therefore keeps its place when the bars get longer or shorter.
 */

/** Time at a position on the axis. Outside the bars, time goes on at the same pace. */
export function timeAt({ time, step }: BarTimes, position: number): number {
  const bar = Math.min(Math.max(Math.floor(position), 0), time.length - 1)
  return (time[bar] ?? 0) + (position - bar) * step
}

/** Position of a time on the axis, which is the reverse of `timeAt`. */
export function positionAt({ time, step }: BarTimes, at: number): number {
  let low = 0
  let high = time.length
  while (low < high) {
    const middle = (low + high) >>> 1
    if ((time[middle] as number) <= at) low = middle + 1
    else high = middle
  }
  const bar = Math.max(low - 1, 0)
  const share = (at - (time[bar] ?? 0)) / step
  return bar + (bar < time.length - 1 ? Math.min(share, 1) : share)
}
