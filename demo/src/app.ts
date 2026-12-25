import type { FetchEvent, Market } from 'tapetiles'
import { at, lowerBound } from './columns'
import { Loader, planFor } from './data/loader'
import { gapsIn, type Point, visible } from './data/select'
import type { Moment } from './data/source'
import { listenToKeys } from './input/keyboard'
import { listenToPointer } from './input/pointer'
import { longestLabel, priceAxis } from './render/axes'
import { Compositor, type Picture, type Scene } from './render/compositor'
import { type Frame, frameFor, plotWidth } from './render/frame'
import { fitLabels, NO_LABELS } from './render/label-column'
import { gapTitle } from './render/notes'
import { type Palette, readPalette } from './render/palette'
import type { Pen } from './render/pen'
import { drawPointer, hitTest } from './render/pointer'
import { Renderer, Surface } from './render/renderer'
import { playOpening } from './story'
import { Details } from './ui/details'
import { find } from './ui/dom'
import type { Message, Notice } from './ui/notice'
import { readingOf, summarise } from './ui/reading'
import { codeFor } from './ui/snippet'
import { TileIndex } from './ui/tile-index'
import { setUpUseDialog } from './ui/use-dialog'
import { formatHash, parseHash } from './url-state'
import { Camera } from './view/camera'
import { footprintFit } from './view/crossover'
import { NO_PRICES, type PriceScale } from './view/ticks'
import { type Interval, limitsFor, spanOf } from './view/transform'

const REST_DELAY = 350
/** Loading shorter than this is not worth mentioning. */
const QUIET_LOADING = 250
const SLOW_LOADING = 4_000

/** A bar or trade being read from the keyboard. */
interface Cursor {
  readonly data: object
  readonly index: number
}

export interface AppOptions {
  readonly market: Market
  readonly manifest: URL
  readonly notice: Notice
}

/** Connects the visitor, the camera, the loader and the drawing. */
export class App {
  readonly #market: Market
  readonly #notice: Notice
  readonly #canvas = find('chart', HTMLCanvasElement)
  readonly #above = find('above', HTMLElement)
  readonly #below = find('below', HTMLElement)
  readonly #announcer = find('announcer', HTMLElement)
  readonly #chart = new Surface(this.#canvas)
  readonly #overlay = new Surface(find('pointer', HTMLCanvasElement))
  readonly #motionQuery = matchMedia('(prefers-reduced-motion: reduce)')
  readonly #compositor = new Compositor()
  readonly #renderer: Renderer
  readonly #loader: Loader
  readonly #camera: Camera
  readonly #tiles: TileIndex
  readonly #details: Details
  #palette: Palette
  #frame: Frame
  #resized = false
  #labels = NO_LABELS
  #prices = NO_PRICES
  #pen: Pen | null = null
  #scene: Scene | null = null
  #point: Point | null = null
  #cursor: Cursor | null = null
  #footprint = false
  #held = false
  #request = 0
  #lastFrame: number | null = null
  #restTimer: ReturnType<typeof setTimeout> | undefined
  #reportTimer: ReturnType<typeof setTimeout> | undefined
  #story: AbortController | null = null
  /** The opening plays only for a visitor who has not followed a link or done anything yet. */
  #untouched: boolean
  #waiting: (() => void)[] = []

  constructor({ market, manifest, notice }: AppOptions) {
    const { info } = market
    this.#market = market
    this.#notice = notice
    this.#palette = readPalette(document.documentElement)
    this.#renderer = new Renderer(this.#chart, info)
    this.#loader = new Loader(market, {
      onChange: () => this.#wake(),
      prefetch: !savesData(),
    })
    const limits = limitsFor(info.first, info.last)
    const linked = parseHash(location.hash, limits)
    this.#untouched = linked === null
    this.#camera = new Camera(
      linked ?? limits.full,
      limits,
      () => this.#wake(),
      () => this.#motionQuery.matches,
    )
    this.#tiles = new TileIndex(find('tiles', HTMLCanvasElement), info)
    this.#details = new Details(info, {
      visit: (moment) => this.#visit(moment),
      toggleFootprint: () => this.#toggleFootprint(),
    })
    this.#frame = this.#measure()
    this.#listen()
    setUpUseDialog(() => codeFor(manifest.href, this.#camera.view, plotWidth(this.#frame)))
    this.#wake()
  }

  /** Offers places to visit. They may arrive after the chart is already in use. */
  addMoments(moments: readonly Moment[]): void {
    this.#details.places(moments)
    if (this.#untouched && moments[0]) this.#open(moments[0])
  }

  onFetch(event: FetchEvent): void {
    this.#tiles.add(event, performance.now())
    this.#wake()
  }

  #listen(): void {
    const width = (): number => plotWidth(this.#frame)
    const share = (x: number): number => Math.min(Math.max((x - this.#frame.left) / width(), 0), 1)

    for (const type of ['pointerdown', 'wheel', 'keydown', 'touchstart'] as const) {
      window.addEventListener(type, () => this.#stopStory(), { capture: true, passive: true })
    }
    listenToPointer(this.#canvas, {
      drag: (dx, scale, x) => {
        this.#details.caption(null)
        this.#camera.drag(-dx / width(), scale, share(x))
      },
      release: (velocity) => this.#camera.coast(-velocity / width(), width()),
      zoom: (factor, x) => {
        this.#details.caption(null)
        this.#camera.zoomBy(factor, share(x))
      },
      scroll: (dx) => this.#camera.drag(dx / width()),
      inspect: (point) => this.#inspect(point),
      hold: (active) => {
        this.#held = active
        if (active) this.#camera.stop()
        this.#wake()
      },
    })
    listenToKeys(this.#canvas, {
      slide: (by) => this.#camera.slideBy(by),
      zoom: (factor) => this.#camera.zoomBy(factor, this.#point ? share(this.#point.x) : 0.5),
      toStart: () => this.#slideToEdge(this.#market.info.first),
      toEnd: () => this.#slideToEdge(this.#market.info.last),
      showAll: () => this.#visit(null),
      step: (direction) => this.#step(direction),
      toggleFootprint: () => this.#toggleFootprint(),
      dismiss: () => {
        this.#details.caption(null)
        this.#inspect(null)
      },
    })

    // A canvas is blank after a new size, so the size waits for the frame that draws it again.
    const relayout = (): void => {
      this.#resized = true
      this.#wake()
    }
    const observer = new ResizeObserver(relayout)
    for (const element of [this.#canvas, this.#above, this.#below]) observer.observe(element)
    watchPixelRatio(relayout)
    matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
      this.#palette = readPalette(document.documentElement)
      this.#wake()
    })
    window.addEventListener('online', () => {
      this.#loader.retry()
      this.#wake()
    })
    window.addEventListener('offline', () => this.#wake())
    window.addEventListener('hashchange', () => {
      const { limits } = this.#camera
      // The full history is stored without a hash, so going back to it leaves none.
      const view = location.hash ? parseHash(location.hash, limits) : limits.full
      if (!view) return
      this.#stopStory()
      this.#details.caption(null)
      void this.#camera.flyTo(view)
    })
  }

  /** Sizes the canvases to the window and fits the plot between the panels. */
  #measure(): Frame {
    const { clientWidth: width, clientHeight: height } = this.#canvas
    const ratio = window.devicePixelRatio || 1
    this.#chart.resize(width, height, ratio)
    this.#overlay.resize(width, height, ratio)
    this.#tiles.resize(ratio)
    const { offsetHeight: above } = this.#above
    const { offsetHeight: below } = this.#below
    const frame = frameFor(width, height, above, below, this.#labels.text)
    const { style } = document.documentElement
    style.setProperty('--plot-top', `${frame.top}px`)
    style.setProperty('--plot-left', `${frame.left}px`)
    style.setProperty('--plot-bottom', `${frame.bottom}px`)
    return frame
  }

  /** Makes room for the price labels. Returns whether that changed the width of the plot. */
  #fitLabels(prices: PriceScale, resting: boolean): boolean {
    const text = longestLabel(this.#chart.ctx, this.#palette, prices)
    const last = this.#labels
    this.#labels = fitLabels(last, text, spanOf(this.#camera.view), resting)
    if (this.#labels.text === last.text) return false
    const { right } = this.#frame
    this.#frame = this.#measure()
    return this.#frame.right !== right
  }

  #wake(): void {
    if (this.#request === 0) this.#request = requestAnimationFrame((now) => this.#tick(now))
  }

  #tick(now: number): void {
    this.#request = 0
    const still = this.#motionQuery.matches
    const elapsed = still ? null : Math.min(now - (this.#lastFrame ?? now - 16), 64)
    this.#lastFrame = now
    if (this.#resized) {
      this.#resized = false
      this.#frame = this.#measure()
    }

    const moving = this.#camera.tick(now)
    const { view } = this.#camera
    const width = plotWidth(this.#frame)
    const fit = footprintFit(spanOf(view) / width)
    const footprint = this.#footprint && fit.kind === 'fits' ? fit.timeframe : null
    this.#loader.update({ view, width, footprint }, !moving && !this.#held)

    const scene = this.#compositor.compose({
      view,
      width,
      main: this.#loader.main,
      under: this.#loader.under,
      final: this.#loader.final,
      elapsed,
      priceStep: 10 ** -this.#market.info.priceDecimals,
    })
    this.#scene = scene
    this.#prices = priceAxis(scene.prices, this.#frame, this.#market.info.priceDecimals)
    const resting = !moving && !this.#held && this.#loader.final && !scene.settling
    const refitted = this.#fitLabels(this.#prices, resting)
    this.#pen = this.#renderer.draw(scene, this.#prices, view, this.#frame, this.#palette)
    this.#drawPointer()
    const glowing = this.#tiles.draw(this.#palette, performance.now(), still)
    this.#details.update({ view, picture: scene.current, stats: this.#market.stats, fit })
    this.#report()

    if (moving || scene.settling || glowing || refitted) this.#wake()
    else this.#lastFrame = null
    if (!moving && !this.#held) this.#rest()
  }

  /** Work that waits until the view has stopped: the address, the summary and the story. */
  #rest(): void {
    if (this.#loader.final) {
      for (const resolve of this.#waiting.splice(0)) resolve()
    }
    clearTimeout(this.#restTimer)
    this.#restTimer = setTimeout(() => {
      const { view, limits } = this.#camera
      const hash = view === limits.full ? '' : formatHash(view)
      if (location.hash !== hash && !this.#story) {
        history.replaceState(null, '', hash || location.pathname + location.search)
      }
      const layer = this.#loader.main
      if (layer && this.#loader.final && !this.#cursor) {
        this.#announce(summarise(layer, view, this.#market.info))
      }
    }, REST_DELAY)
  }

  /** Tells the visitor when data is loading, missing or could not be loaded. */
  #report(): void {
    clearTimeout(this.#reportTimer)
    const { state, final } = this.#loader
    let waited = 0
    if (state.kind === 'loading') {
      waited = performance.now() - state.since
      const next = [QUIET_LOADING, SLOW_LOADING].find((limit) => limit > waited)
      if (next) this.#reportTimer = setTimeout(() => this.#report(), next - waited + 5)
    }
    this.#details.loading(!final && state.kind === 'loading' && waited >= QUIET_LOADING)
    this.#notice.show(this.#message(waited))
  }

  #message(waited: number): Message | null {
    const { state, final, main } = this.#loader
    const place = main ? 'aside' : 'centre'
    if (state.kind === 'failed') {
      const kept = main ? ' The chart shows what was already downloaded.' : ''
      const cause = navigator.onLine
        ? `Part of the data could not be loaded. ${state.error.message}.`
        : 'You are offline.'
      const action = { label: 'Try again', run: () => this.#loader.retry() }
      return { text: `${cause}${kept}`, place, action }
    }
    if (state.kind === 'loading' && waited >= SLOW_LOADING) {
      return { text: 'The connection is slow. Still loading this range.', place }
    }
    if (state.kind === 'loading' && !main && waited >= QUIET_LOADING) {
      return { text: 'Loading trades.', place }
    }
    return final && main ? this.#emptyMessage(main.data) : null
  }

  #emptyMessage(data: Parameters<typeof visible>[0]): Message | null {
    const { view } = this.#camera
    const { start, end } = visible(data, view)
    if (end > start || this.#camera.moving) return null
    const gap = gapsIn(this.#market.info.gaps, view)[0]
    const text = gap ? `${gapTitle(gap)}. No trades in this range.` : 'No trades in this range.'
    const action = { label: 'Zoom out', run: () => this.#camera.zoomBy(4, 0.5) }
    return { text, place: 'centre', action }
  }

  #inspect(point: Point | null): void {
    this.#cursor = null
    this.#point = point
    this.#drawPointer()
  }

  #drawPointer(): void {
    const pen = this.#pen
    if (!pen) return
    const picture = this.#scene?.current ?? null
    const point = this.#cursor ? this.#cursorPoint(pen, picture) : this.#point
    const { left, right, top, bottom } = pen.frame
    if (!point || point.x < left || point.x > right || point.y < top || point.y > bottom) {
      this.#overlay.clear()
      this.#details.reading(null)
      return
    }
    const { info } = this.#market
    const hit = hitTest(pen, picture, info.gaps, point)
    const digits = { all: info.priceDecimals, axis: this.#prices.decimals }
    drawPointer(this.#overlay, pen, hit, point, digits)
    this.#details.reading(readingOf(hit, info))
  }

  /** Where the keyboard reading sits now. It follows its bar or trade as the view moves. */
  #cursorPoint(pen: Pen, picture: Picture | null): Point | null {
    const items = itemsOf(picture)
    if (!items || !this.#cursor || items.data !== this.#cursor.data) return null
    const { index } = this.#cursor
    return {
      x: pen.x(at(items.data.time, index) + items.step / 2),
      y: pen.y(at(items.price, index)),
    }
  }

  #step(direction: 1 | -1): void {
    const items = itemsOf(this.#scene?.current ?? null)
    if (!items || items.data.time.length === 0) return
    const { view } = this.#camera
    const { data } = items
    const last = data.time.length - 1
    const middle = lowerBound(data.time, (view.from + view.to) / 2)
    const from = this.#cursor?.data === data ? this.#cursor.index + direction : middle
    const index = Math.min(Math.max(from, 0), last)
    this.#cursor = { data, index }
    const time = at(data.time, index)
    if (time < view.from || time > view.to) this.#camera.slideBy(direction * 0.5)
    this.#drawPointer()
    const hit =
      data.kind === 'bars'
        ? ({ kind: 'bar', bars: data, index } as const)
        : ({ kind: 'trade', trades: data, index, radius: 0 } as const)
    const reading = readingOf(hit, this.#market.info) ?? []
    this.#announce(reading.map(([name, value]) => `${name} ${value}`.trim()).join(', '))
  }

  #announce(text: string): void {
    if (this.#announcer.textContent !== text) this.#announcer.textContent = text
  }

  #slideToEdge(time: number): void {
    const half = spanOf(this.#camera.view) / 2
    this.#camera.slideTo({ from: time - half, to: time + half })
  }

  #toggleFootprint(): void {
    if (this.#market.info.binSize === null) return
    this.#footprint = !this.#footprint
    this.#details.footprintOn(this.#footprint)
    const { view } = this.#camera
    const width = plotWidth(this.#frame)
    const fit = footprintFit(spanOf(view) / width)
    if (this.#footprint && fit.kind !== 'fits') this.#camera.slideTo(readable(view, width))
    this.#wake()
  }

  /** Flies to a moment, or to the full history. The place left behind stays in the history. */
  #visit(moment: Moment | null): void {
    this.#stopStory()
    history.pushState(null, '', location.href)
    const view: Interval = moment?.view ?? this.#camera.limits.full
    this.#details.caption(null)
    void this.#camera.flyTo(view).then((arrived) => {
      if (arrived) this.#details.caption(moment)
    })
  }

  #open(moment: Moment): void {
    const story = new AbortController()
    this.#story = story
    const stage = {
      camera: this.#camera,
      settled: (signal: AbortSignal) => this.#settled(signal),
      caption: (shown: Moment | null) => this.#details.caption(shown),
      prepare: (view: Interval) => this.#prepare(view, story.signal),
      reducedMotion: this.#motionQuery.matches,
    }
    void playOpening(moment, stage, story.signal).finally(() => {
      if (this.#story === story) this.#story = null
      this.#wake()
    })
  }

  #stopStory(): void {
    this.#untouched = false
    this.#story?.abort()
    this.#story = null
  }

  #settled(signal: AbortSignal): Promise<void> {
    return new Promise((resolve) => {
      this.#waiting.push(resolve)
      signal.addEventListener('abort', () => resolve(), { once: true })
      this.#wake()
    })
  }

  #prepare(view: Interval, signal: AbortSignal): void {
    const plan = planFor({ view, width: plotWidth(this.#frame), footprint: null })
    const { range, width, maxTrades } = plan
    void this.#market.prefetch({ ...range, width, maxTrades, signal })
  }
}

interface Items {
  readonly data: Picture['candles'] | NonNullable<Picture['trades']>
  readonly price: Float64Array
  /** Length of one item. Trades have none. */
  readonly step: number
}

/** The things a reading steps through: trades once dots dominate, otherwise bars. */
function itemsOf(picture: Picture | null): Items | null {
  if (!picture) return null
  const { trades, candles, dots, cells } = picture
  if (trades && !cells && dots > 0.5) return { data: trades, price: trades.price, step: 0 }
  return { data: candles, price: candles.close, step: candles.step }
}

/** The closest zoom at which volume by price can be read. */
function readable(view: Interval, width: number): Interval {
  const centre = (view.from + view.to) / 2
  let span = spanOf(view)
  for (;;) {
    const fit = footprintFit(span / width)
    if (fit.kind === 'fits') return { from: centre - span / 2, to: centre + span / 2 }
    span *= fit.kind === 'zoom-in' ? 0.8 : 1.25
  }
}

function savesData(): boolean {
  const { connection } = navigator as Navigator & { connection?: { saveData?: boolean } }
  return connection?.saveData === true
}

/** Calls back when the window moves to a screen with another pixel density. */
function watchPixelRatio(changed: () => void): void {
  matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`).addEventListener(
    'change',
    () => {
      changed()
      watchPixelRatio(changed)
    },
    { once: true },
  )
}
