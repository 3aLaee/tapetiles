import { type Interval, spanOf } from './transform'

const COAST_TIME = 325
const COAST_END_PX = 0.5

/** Distance covered `elapsed` ms after release at `velocity` px/ms, slowing down by friction. */
export function coastOffset(velocity: number, elapsed: number): number {
  return velocity * COAST_TIME * (1 - Math.exp(-elapsed / COAST_TIME))
}

/** Time until less than half a pixel is left to travel. Zero when the release was too slow. */
export function coastDuration(velocity: number): number {
  const distance = Math.abs(velocity) * COAST_TIME
  return distance > COAST_END_PX ? COAST_TIME * Math.log(distance / COAST_END_PX) : 0
}

export interface Sample {
  readonly time: number
  readonly x: number
}

const RELEASE_WINDOW = 90
/** A faster flick would carry the visitor several screens away from what they were reading. */
const FASTEST_RELEASE = 4

/** Pointer speed in px/ms over the last moments before release. A held pointer gives zero. */
export function releaseVelocity(samples: readonly Sample[], now: number): number {
  const recent = samples.filter((sample) => now - sample.time <= RELEASE_WINDOW)
  const first = recent[0]
  const last = recent.at(-1)
  if (!first || !last || last.time - first.time < 8) return 0
  const velocity = (last.x - first.x) / (last.time - first.time)
  return Math.min(Math.max(velocity, -FASTEST_RELEASE), FASTEST_RELEASE)
}

/** Share of the remaining distance to cover in `elapsed` ms, whatever the frame rate. */
export function easeShare(elapsed: number, timeConstant: number): number {
  return 1 - Math.exp(-elapsed / timeConstant)
}

export function easeInOut(t: number): number {
  return t < 0.5 ? 4 * t ** 3 : 1 - (2 - 2 * t) ** 3 / 2
}

export interface Flight {
  /** Perceived length of the path. Flights of equal length per second feel equally fast. */
  readonly length: number
  at(share: number): Interval
}

const CURVE = Math.SQRT2

/**
 * The smoothest path between two views: it zooms out, travels and zooms in at a constant
 * perceived speed. From "Smooth and efficient zooming and panning", van Wijk and Nuij, 2003,
 * reduced to one dimension.
 */
export function flight(start: Interval, end: Interval): Flight {
  const w0 = spanOf(start)
  const w1 = spanOf(end)
  const c0 = (start.from + start.to) / 2
  const distance = (end.from + end.to) / 2 - c0
  const d = Math.abs(distance)
  const around = (centre: number, span: number): Interval => ({
    from: centre - span / 2,
    to: centre + span / 2,
  })
  const finish = (share: number, path: (share: number) => Interval): Interval =>
    share <= 0 ? start : share >= 1 ? end : path(share)

  if (d < 1e-6 * Math.min(w0, w1)) {
    const length = Math.abs(Math.log(w1 / w0)) / CURVE
    return {
      length,
      at: (share) => finish(share, (s) => around(c0 + distance * s, w0 * (w1 / w0) ** s)),
    }
  }

  const rho2 = CURVE ** 2
  const b0 = (w1 ** 2 - w0 ** 2 + rho2 ** 2 * d ** 2) / (2 * w0 * rho2 * d)
  const b1 = (w1 ** 2 - w0 ** 2 - rho2 ** 2 * d ** 2) / (2 * w1 * rho2 * d)
  // asinh keeps its precision where the textbook ln(sqrt(b^2 + 1) - b) cancels to zero.
  const r0 = -Math.asinh(b0)
  const r1 = -Math.asinh(b1)
  const length = (r1 - r0) / CURVE
  return {
    length,
    at: (share) =>
      finish(share, (s) => {
        const r = r0 + (r1 - r0) * s
        const travelled = (w0 / (rho2 * d)) * (Math.cosh(r0) * Math.tanh(r) - Math.sinh(r0))
        return around(c0 + distance * travelled, (w0 * Math.cosh(r0)) / Math.cosh(r))
      }),
  }
}
