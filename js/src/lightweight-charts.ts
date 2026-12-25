import type { IChartApi, ISeriesApi, Logical, UTCTimestamp } from 'lightweight-charts'
import { positionAt, timeAt } from './axis.js'
import { pickLevel } from './levels.js'
import { toMillis, toTimeframe } from './time.js'
import type { Bars, Market, TimeRange } from './types.js'

const DEFAULT_BAR_WIDTH = 4
/** Bars to load on each side, in views. A single drag cannot move further than one view. */
const MARGIN = 2
/** Widens the margin when it falls in a period without trades, such as a weekend. */
const MARGIN_GROWTH = 4
/** Rounding in the chart must not make the level flip back and forth. */
const LEVEL_TOLERANCE = 1.01

export interface ConnectOptions {
  chart: IChartApi
  /** A candlestick series, or another one that draws open, high, low and close. */
  candles: ISeriesApi<'Candlestick'> | ISeriesApi<'Bar'>
  /** Shows the total volume of each bar. */
  volume?: ISeriesApi<'Histogram'>
  /** What to show first. Defaults to the whole dataset. */
  range?: TimeRange
  /** Narrowest bar in CSS pixels before longer ones take over. Defaults to 4. */
  minBarWidth?: number
  /** Called when loading fails. By default the error is reported like an uncaught one. */
  onError?: (error: unknown) => void
}

/**
 * Keeps a chart filled with the bars that fit its zoom level, and loads more as the user pans
 * and zooms. The series given here must be the ones that define the time scale: other series
 * on the same chart may only use times of the same bars.
 *
 * @returns a function that disconnects the chart and cancels what is still loading.
 */
export function connect(market: Market, options: ConnectOptions): () => void {
  const connection = new Connection(market, options)
  return () => connection.disconnect()
}

/** Milliseconds, in fractions where the edge of the view cuts through a bar. */
interface Span {
  from: number
  to: number
}

/** Bars of one level, with the range that was asked for. */
interface Loaded extends Span {
  level: number
  bars: Bars
}

interface Load extends Span {
  level: number
  controller: AbortController
}

class Connection {
  private readonly steps: number[]
  private readonly minBarWidth: number
  private view: Span
  private shown: Loaded | null = null
  /** Bars that arrived during a drag. The chart would jump if they were drawn right away. */
  private waiting: Loaded | null = null
  private load: Load | null = null
  /** Set until the chart has applied a range of ours, because it reports others before that. */
  private settling = false
  /** Pointers that are pressed on the chart, which means that it may be dragged. */
  private readonly pointers = new Set<number>()
  /** Aborted on disconnect, which removes the listeners on the page. */
  private readonly connected = new AbortController()

  constructor(
    private readonly market: Market,
    private readonly options: ConnectOptions,
  ) {
    const { chart, range, minBarWidth = DEFAULT_BAR_WIDTH } = options
    if (!(minBarWidth > 0)) throw new RangeError('minBarWidth must be greater than zero')
    this.minBarWidth = minBarWidth
    this.steps = market.info.timeframes.map((name) => toMillis(toTimeframe(name)))
    this.view = {
      from: Number(range?.from ?? market.info.first),
      to: Number(range?.to ?? market.info.end),
    }
    if (!(this.view.from < this.view.to)) throw new RangeError('range must not be empty')

    this.watchPointers(chart.chartElement())
    chart.timeScale().subscribeVisibleLogicalRangeChange(this.onMove)
    chart.timeScale().subscribeSizeChange(this.onMove)
    this.update()
  }

  disconnect(): void {
    const { chart } = this.options
    this.connected.abort()
    chart.timeScale().unsubscribeVisibleLogicalRangeChange(this.onMove)
    chart.timeScale().unsubscribeSizeChange(this.onMove)
    this.cancel()
    this.waiting = null
    this.shown = null
  }

  private readonly onMove = (): void => {
    if (this.settling) return
    this.readView()
    this.update()
  }

  private watchPointers(element: HTMLElement): void {
    const { signal } = this.connected
    const page = element.ownerDocument
    const press = ({ pointerId }: PointerEvent) => this.pointers.add(pointerId)
    const release = ({ pointerId }: PointerEvent) => {
      this.pointers.delete(pointerId)
      this.showWaiting()
    }
    // A release outside the window, or while a dialog is open, never reaches the page.
    const move = (event: PointerEvent) => {
      if (event.buttons === 0) release(event)
    }
    const leave = () => {
      this.pointers.clear()
      this.showWaiting()
    }
    element.addEventListener('pointerdown', press, { signal })
    page.addEventListener('pointerup', release, { signal })
    page.addEventListener('pointercancel', release, { signal })
    page.addEventListener('pointermove', move, { signal })
    page.defaultView?.addEventListener('blur', leave, { signal })
  }

  private showWaiting(): void {
    if (this.pointers.size === 0 && this.waiting) this.show(this.waiting)
  }

  private readView(): void {
    const range = this.options.chart.timeScale().getVisibleLogicalRange()
    if (!this.shown || !range) return
    // The chart counts from the middle of a bar, and its range ends in the middle of the last.
    this.view = {
      from: timeAt(this.shown.bars, range.from),
      to: timeAt(this.shown.bars, range.to + 1),
    }
  }

  /** Starts a load if the view needs one, and cancels one that no longer fits the view. */
  private update(): void {
    if (this.options.chart.timeScale().width() === 0) return
    const level = this.chooseLevel()
    const current = this.waiting ?? this.shown
    if (current && current.level === level && this.missing(current).length === 0) {
      this.cancel()
      return
    }
    const { load, view } = this
    if (load?.level === level && load.from <= view.from && load.to >= view.to) return
    this.cancel()
    void this.start(level)
  }

  private async start(level: number): Promise<void> {
    const controller = new AbortController()
    const load: Load = { level, controller, ...this.view }
    this.load = load
    try {
      const loaded = await this.fetch(load)
      if (this.load !== load) return
      this.load = null
      if (this.pointers.size > 0) this.waiting = loaded
      else this.show(loaded)
    } catch (error) {
      if (this.load !== load) return
      this.load = null
      const { onError = reportError } = this.options
      onError(error)
    }
  }

  private async fetch(load: Load): Promise<Loaded> {
    const { info } = this.market
    const { level, controller } = load
    const { signal } = controller
    const timeframe = info.timeframes[level] as string
    const span = this.shown ? this.visibleBars(this.shown) * this.stepOf(this.shown.level) : 0
    const margin = MARGIN * (span || this.view.to - this.view.from)
    let before = margin
    let after = margin
    for (;;) {
      load.from = Math.max(this.view.from - before, 0)
      load.to = this.view.to + after
      const { from, to } = load
      const bars = await this.market.bars({ timeframe, from, to, signal })
      const loaded = { level, from, to, bars }
      const missing = this.missing(loaded)
      if (missing.length === 0) return loaded
      if (missing.includes('before')) before *= MARGIN_GROWTH
      if (missing.includes('after')) after *= MARGIN_GROWTH
    }
  }

  private show(loaded: Loaded): void {
    const { chart, candles, volume } = this.options
    this.readView()
    this.waiting = null
    this.shown = loaded
    this.settling = true
    const { bars } = loaded
    const { time, open, high, low, close } = bars
    const seconds = Array.from(time, (at) => (at / 1000) as UTCTimestamp)
    candles.setData(
      seconds.map((at, i) => ({
        time: at,
        open: open[i] as number,
        high: high[i] as number,
        low: low[i] as number,
        close: close[i] as number,
      })),
    )
    volume?.setData(seconds.map((at, i) => ({ time: at, value: totalVolume(bars, i) })))
    const from = positionAt(bars, this.view.from)
    // A chart shows at least two bars, and refuses the reversed range of a view without trades.
    const to = Math.max(positionAt(bars, this.view.to), from + 2)
    chart.timeScale().setVisibleLogicalRange({ from: from as Logical, to: (to - 1) as Logical })
    // The chart asked for its frame first, so it has applied the range when this runs.
    requestAnimationFrame(() => {
      this.settling = false
      if (this.shown) this.onMove()
    })
  }

  /** Sides with less than one view of bars to spare, where the dataset has more. */
  private missing({ bars, from, to }: Loaded): ('before' | 'after')[] {
    const { info } = this.market
    const left = positionAt(bars, this.view.from)
    const right = positionAt(bars, this.view.to)
    const missing: ('before' | 'after')[] = []
    if (left < right - left && from > info.first) missing.push('before')
    if (bars.time.length - right < right - left && to < info.end) missing.push('after')
    return missing
  }

  /** Counts bars instead of time, so that a weekend in view does not look like zooming out. */
  private chooseLevel(): number {
    const { chart } = this.options
    const timeScale = chart.timeScale()
    const barWidth = Math.max(this.minBarWidth, timeScale.options().minBarSpacing)
    const maxBars = timeScale.width() / barWidth
    if (!this.shown) return pickLevel(this.steps, this.view.to - this.view.from, maxBars)

    const { level } = this.shown
    const count = this.visibleBars(this.shown)
    const best = pickLevel(this.steps, count * this.stepOf(level), maxBars)
    return best > level && count <= maxBars * LEVEL_TOLERANCE ? level : best
  }

  private visibleBars({ bars }: Loaded): number {
    return positionAt(bars, this.view.to) - positionAt(bars, this.view.from)
  }

  private stepOf(level: number): number {
    return this.steps[level] as number
  }

  private cancel(): void {
    this.load?.controller.abort()
    this.load = null
  }
}

function totalVolume({ volumeBuy, volumeSell, volumeUnknown }: Bars, bar: number): number {
  return (volumeBuy[bar] as number) + (volumeSell[bar] as number) + (volumeUnknown[bar] as number)
}
