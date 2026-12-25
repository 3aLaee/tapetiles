import { coastDuration, coastOffset, easeInOut, easeShare, type Flight, flight } from './motion'
import {
  approach,
  clampView,
  type Interval,
  type Limits,
  panBy,
  spanOf,
  zoomAround,
} from './transform'

const GLIDE_TIME = 70
const GLIDE_END = 0.0004
const FLIGHT_PACE = 430
const LONGEST_FLIGHT = 4_200
const LONGEST_STEP = 100

type Motion =
  | { readonly kind: 'glide'; readonly target: Interval }
  | {
      readonly kind: 'coast'
      readonly velocity: number
      readonly duration: number
      elapsed: number
    }
  | {
      readonly kind: 'flight'
      readonly path: Flight
      readonly duration: number
      elapsed: number
      readonly finish: (arrived: boolean) => void
    }

/** Owns the visible range and moves it. Call `tick` once per frame. */
export class Camera {
  readonly limits: Limits
  readonly #wake: () => void
  readonly #still: () => boolean
  #view: Interval
  #motion: Motion | null = null
  #last: number | null = null

  /**
   * `wake` asks for a frame. `still` tells whether the visitor prefers reduced motion, in
   * which case every move is a jump.
   */
  constructor(view: Interval, limits: Limits, wake: () => void, still: () => boolean) {
    this.limits = limits
    this.#view = clampView(view, limits)
    this.#wake = wake
    this.#still = still
  }

  get view(): Interval {
    return this.#view
  }

  get moving(): boolean {
    return this.#motion !== null
  }

  /** Where the current motion will end, as far as that is known. */
  get destination(): Interval {
    return this.#motion?.kind === 'glide' ? this.#motion.target : this.#view
  }

  jumpTo(view: Interval): void {
    this.stop()
    this.#view = clampView(view, this.limits)
    this.#wake()
  }

  /** Moves with the pointer, without easing. */
  drag(share: number, factor = 1, anchor = 0.5): void {
    this.jumpTo(panBy(zoomAround(this.#view, factor, anchor), share))
  }

  /** Zooms smoothly and keeps the moment under `anchor` in place. */
  zoomBy(factor: number, anchor: number): void {
    const { minSpan, full } = this.limits
    const span = Math.min(Math.max(spanOf(this.destination) * factor, minSpan), spanOf(full))
    this.#glideTo(zoomAround(this.#view, span / spanOf(this.#view), anchor))
  }

  slideBy(share: number): void {
    this.#glideTo(panBy(this.destination, share))
  }

  slideTo(view: Interval): void {
    this.#glideTo(view)
  }

  /** Lets the view run on after a drag. `velocity` is in views per millisecond, `width` in pixels. */
  coast(velocity: number, width: number): void {
    const duration = coastDuration(velocity * width)
    if (this.#still() || duration === 0) return
    this.#begin({ kind: 'coast', velocity, duration, elapsed: 0 })
  }

  /** Flies to a view. Resolves to false when something interrupted it. */
  flyTo(view: Interval): Promise<boolean> {
    const target = clampView(view, this.limits)
    if (this.#still()) {
      this.jumpTo(target)
      return Promise.resolve(true)
    }
    this.stop()
    const path = flight(this.#view, target)
    const duration = Math.min(path.length * FLIGHT_PACE, LONGEST_FLIGHT)
    return new Promise((finish) => {
      this.#begin({ kind: 'flight', path, duration, elapsed: 0, finish })
    })
  }

  stop(): void {
    const motion = this.#motion
    this.#motion = null
    if (motion?.kind === 'flight') motion.finish(false)
  }

  /** Advances the current motion. Returns whether the view is still moving. */
  tick(now: number): boolean {
    const motion = this.#motion
    if (!motion) return false
    // A tab that was in the background would otherwise skip the whole motion.
    const step = Math.min(now - (this.#last ?? now), LONGEST_STEP)
    this.#last = now
    if (motion.kind === 'glide') this.#glide(motion.target, step)
    else if (motion.kind === 'coast') this.#coast(motion, step)
    else this.#fly(motion, step)
    return this.#motion !== null
  }

  #glideTo(view: Interval): void {
    const target = clampView(view, this.limits)
    if (this.#still()) this.jumpTo(target)
    else this.#begin({ kind: 'glide', target })
  }

  #begin(motion: Motion): void {
    const running = this.#motion !== null
    this.stop()
    this.#motion = motion
    if (!running) this.#last = null
    this.#wake()
  }

  #glide(target: Interval, step: number): void {
    const next = approach(this.#view, target, easeShare(step, GLIDE_TIME))
    const span = spanOf(target)
    const left = Math.max(Math.abs(next.from - target.from), Math.abs(next.to - target.to))
    const arrived = left < span * GLIDE_END
    this.#view = arrived ? target : next
    if (arrived) this.#motion = null
  }

  #coast(motion: Extract<Motion, { kind: 'coast' }>, step: number): void {
    const { velocity, duration, elapsed } = motion
    motion.elapsed = Math.min(elapsed + step, duration)
    const share = coastOffset(velocity, motion.elapsed) - coastOffset(velocity, elapsed)
    const moved = clampView(panBy(this.#view, share), this.limits)
    const blocked = share !== 0 && moved.from === this.#view.from
    this.#view = moved
    if (blocked || motion.elapsed >= duration) this.#motion = null
  }

  #fly(motion: Extract<Motion, { kind: 'flight' }>, step: number): void {
    motion.elapsed += step
    const share = motion.duration > 0 ? Math.min(motion.elapsed / motion.duration, 1) : 1
    this.#view = clampView(motion.path.at(easeInOut(share)), this.limits)
    if (share < 1) return
    this.#motion = null
    motion.finish(true)
  }
}
