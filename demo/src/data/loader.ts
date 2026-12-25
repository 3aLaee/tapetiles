import type { Bars, Footprint, Market, Trades } from 'tapetiles'
import { readerWidth, tradeBudget } from '../view/crossover'
import { covers, type Interval, overlaps, padded, spanOf } from '../view/transform'

/** What should be on screen. `footprint` is a timeframe, or null for the normal chart. */
export interface Target {
  readonly view: Interval
  readonly width: number
  readonly footprint: string | null
}

/** One request to the reader, and the target it was made for. */
export interface Plan {
  readonly range: Interval
  /** Width to give the reader, which decides the length of the bars. */
  readonly width: number
  readonly maxTrades: number
  readonly footprint: string | null
  readonly target: Target
}

export interface Layer {
  readonly data: Bars | Trades
  readonly cells: Footprint | null
  readonly range: Interval
  /** The request this layer answers in full, or null for a stand-in found in memory. */
  readonly plan: Plan | null
}

export type LoadState =
  | { readonly kind: 'idle' }
  | { readonly kind: 'loading'; readonly since: number }
  | { readonly kind: 'failed'; readonly error: Error }

export interface LoaderOptions {
  /** Called when there is something new to draw or report. */
  readonly onChange: () => void
  /** Load neighbouring data while idle. Turned off for visitors who save data. */
  readonly prefetch: boolean
}

/** Extra on each side, as a share of the view, so that a short pan needs no request. */
const MARGIN = 0.25
/** Zoom change at which a plan no longer gives the right level of detail. */
const DRIFT_MOVING = 1.35
const DRIFT_RESTING = 1.01
const DRIFT_USEFUL = 2
/** Shortest time between requests while the view keeps moving. */
const PACE = 90
const PREFETCH_DELAY = 350

export function planFor(target: Target): Plan {
  // The reader does not limit a footprint's range, so it gets no more than what is on screen.
  const margin = target.footprint === null ? MARGIN : 0
  const scale = 1 + 2 * margin
  const range = padded(target.view, margin)
  return {
    range: { from: Math.max(range.from, 0), to: range.to },
    width: readerWidth(target.width * scale),
    maxTrades: Math.round(tradeBudget(target.width) * scale),
    footprint: target.footprint,
    target,
  }
}

/** Whether a plan's answer suits a target, allowing the zoom to differ by a factor of `drift`. */
export function suits(plan: Plan, target: Target, drift: number): boolean {
  return covers(plan.range, target.view) && sameDetail(plan, target, drift)
}

function sameDetail(plan: Plan, target: Target, drift: number): boolean {
  const zoom = spanOf(target.view) / target.width / (spanOf(plan.target.view) / plan.target.width)
  return plan.footprint === target.footprint && zoom <= drift && zoom >= 1 / drift
}

/** Whether a running request is worth finishing although the view has moved on. */
function useful(plan: Plan, target: Target): boolean {
  const { view } = target
  const shared = Math.min(plan.range.to, view.to) - Math.max(plan.range.from, view.from)
  return sameDetail(plan, target, DRIFT_USEFUL) && shared >= spanOf(view) / 2
}

/** Whether a layer has the volume by price that the target asks for, which memory never offers. */
const showsCells = (layer: Layer, target: Target): boolean =>
  layer.cells !== null && layer.plan?.footprint === target.footprint

/** Length of time one item stands for. Single trades are finer than any bar. */
const coarseness = (data: Bars | Trades): number => (data.kind === 'bars' ? data.step : 0)

/**
 * Keeps the screen filled while the view moves: shows the best data in memory at once, then
 * replaces it with the full answer. At most one request is active, and it is cancelled as
 * soon as its answer would be of no use.
 */
export class Loader {
  readonly #market: Market
  readonly #options: LoaderOptions
  #target: Target | null = null
  #resting = true
  #main: Layer | null = null
  #under: Layer | null = null
  #peeked: Plan | null = null
  #pending: { plan: Plan; controller: AbortController; since: number } | null = null
  #failure: { plan: Plan; error: Error } | null = null
  #prefetching: AbortController | null = null
  #startedAt = Number.NEGATIVE_INFINITY
  #paceTimer: ReturnType<typeof setTimeout> | undefined
  #prefetchTimer: ReturnType<typeof setTimeout> | undefined

  constructor(market: Market, options: LoaderOptions) {
    this.#market = market
    this.#options = options
  }

  /** The most detailed data available. */
  get main(): Layer | null {
    return this.#main
  }

  /** Coarser data to show where `main` does not reach. */
  get under(): Layer | null {
    return this.#under
  }

  get state(): LoadState {
    if (this.#pending) return { kind: 'loading', since: this.#pending.since }
    return this.#failure ? { kind: 'failed', error: this.#failure.error } : { kind: 'idle' }
  }

  /** Whether the screen shows the complete answer for the current view. */
  get final(): boolean {
    return this.#target !== null && this.#answers(this.#target)
  }

  /** Call on every change of view, and once more when it comes to rest. */
  update(target: Target, resting: boolean): void {
    this.#target = target
    this.#resting = resting
    if (this.#answers(target)) {
      this.#under = null
      this.#cancelPending()
      this.#failure = null
      this.#schedulePrefetch()
      return
    }
    this.#peek(target)
    const running = this.#pending?.plan
    if (running && (resting ? suits(running, target, DRIFT_RESTING) : useful(running, target))) {
      return
    }
    if (this.#failure && suits(this.#failure.plan, target, DRIFT_MOVING)) return
    const wait = resting ? 0 : this.#startedAt + PACE - performance.now()
    clearTimeout(this.#paceTimer)
    if (wait > 0) this.#paceTimer = setTimeout(this.#options.onChange, wait)
    else this.#start(planFor(target))
  }

  /** Tries again after a failure. */
  retry(): void {
    if (!this.#failure || !this.#target) return
    this.#failure = null
    this.#start(planFor(this.#target))
    this.#options.onChange()
  }

  #answers(target: Target): boolean {
    const plan = this.#main?.plan
    return plan != null && suits(plan, target, this.#resting ? DRIFT_RESTING : DRIFT_MOVING)
  }

  #peek(target: Target): void {
    if (this.#peeked && suits(this.#peeked, target, DRIFT_MOVING)) return
    const plan = planFor(target)
    this.#peeked = plan
    const { range, width, maxTrades } = plan
    const data = this.#market.peek({ ...range, width, maxTrades })
    if (!data) return
    const found: Layer = { data, cells: null, range, plan: null }
    const main = this.#main
    const mainHelps = main !== null && overlaps(main.range, target.view)
    if (mainHelps && (showsCells(main, target) || coarseness(main.data) <= coarseness(data))) {
      this.#under = covers(main.range, target.view) ? null : found
    } else {
      this.#main = found
      this.#under = null
    }
  }

  #start(plan: Plan): void {
    this.#cancelPending()
    this.#cancelPrefetch()
    const controller = new AbortController()
    const pending = { plan, controller, since: performance.now() }
    this.#pending = pending
    this.#startedAt = pending.since
    this.#load(plan, controller.signal).then(
      (layer) => {
        if (this.#pending !== pending) return
        this.#pending = null
        this.#failure = null
        this.#main = layer
        this.#under = null
        this.#peeked = null
        this.#options.onChange()
      },
      (reason: unknown) => {
        if (this.#pending !== pending) return
        this.#pending = null
        const error = reason instanceof Error ? reason : new Error(String(reason))
        this.#failure = { plan, error }
        this.#options.onChange()
      },
    )
  }

  async #load(plan: Plan, signal: AbortSignal): Promise<Layer> {
    const { range, width, maxTrades, footprint } = plan
    if (footprint === null) {
      const data = await this.#market.view({ ...range, width, maxTrades, signal })
      return { data, cells: null, range, plan }
    }
    const request = { ...range, timeframe: footprint, signal }
    const [data, cells] = await Promise.all([
      this.#market.bars(request),
      this.#market.footprint(request),
    ])
    return { data, cells, range, plan }
  }

  #cancelPending(): void {
    this.#pending?.controller.abort()
    this.#pending = null
  }

  #cancelPrefetch(): void {
    clearTimeout(this.#prefetchTimer)
    this.#prefetchTimer = undefined
    this.#prefetching?.abort()
    this.#prefetching = null
  }

  /** Once per settled view: loads what the next pan or zoom is likely to need. */
  #schedulePrefetch(): void {
    if (!this.#options.prefetch || !this.#resting || this.#prefetching || this.#prefetchTimer) {
      return
    }
    this.#prefetchTimer = setTimeout(() => {
      if (!this.#target) return
      const { view, width } = this.#target
      this.#prefetching = new AbortController()
      void this.#market.prefetch({
        ...view,
        width: readerWidth(width),
        maxTrades: tradeBudget(width),
        signal: this.#prefetching.signal,
      })
    }, PREFETCH_DELAY)
  }
}
