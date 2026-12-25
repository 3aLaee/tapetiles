import type { MarketInfo } from 'tapetiles'
import { joinExtents, priceExtent } from '../data/select'
import type { PriceScale } from '../view/ticks'
import type { Interval } from '../view/transform'
import { drawBorder, drawGrid, drawLabels, timeAxis } from './axes'
import { drawCandles, drawVolume } from './candles'
import type { Picture, Scene } from './compositor'
import { drawFootprint, FootprintRows } from './footprint'
import type { Frame } from './frame'
import { drawEdges, drawGapLabels, drawGaps } from './notes'
import type { Palette } from './palette'
import { createPen, type Pen } from './pen'
import { drawDots, drawPath } from './trades'

/** How strongly stand-in data is drawn compared with the final answer. */
const STAND_IN = 0.45

/** A canvas whose backing store matches the screen's own pixels. */
export class Surface {
  readonly ctx: CanvasRenderingContext2D
  readonly #canvas: HTMLCanvasElement
  width = 0
  height = 0
  ratio = 1

  constructor(canvas: HTMLCanvasElement) {
    const ctx = canvas.getContext('2d')
    if (!ctx) throw new Error('This browser cannot draw on a canvas.')
    this.#canvas = canvas
    this.ctx = ctx
  }

  /** Setting a canvas size clears it, even to the same value, so nothing is set without need. */
  resize(width: number, height: number, ratio: number): void {
    if (width === this.width && height === this.height && ratio === this.ratio) return
    this.width = width
    this.height = height
    this.ratio = ratio
    this.#canvas.width = Math.round(width * ratio)
    this.#canvas.height = Math.round(height * ratio)
  }

  clear(): void {
    this.ctx.setTransform(this.ratio, 0, 0, this.ratio, 0, 0)
    this.ctx.clearRect(0, 0, this.width, this.height)
  }
}

export class Renderer {
  readonly #surface: Surface
  readonly #info: MarketInfo
  readonly #footprint = new FootprintRows()

  constructor(surface: Surface, info: MarketInfo) {
    this.#surface = surface
    this.#info = info
  }

  /** Draws one frame and returns its mapping from data to pixels, for the pointer. */
  draw(scene: Scene, price: PriceScale, view: Interval, frame: Frame, palette: Palette): Pen {
    const surface = this.#surface
    const { ctx } = surface
    const { gaps, first, last } = this.#info
    surface.clear()
    const pen = createPen(ctx, surface.ratio, palette, frame, view, scene.prices)
    const axes = { time: timeAxis(pen), price }
    const strength = STAND_IN + (1 - STAND_IN) * scene.solidity

    drawGrid(pen, axes)
    ctx.save()
    ctx.beginPath()
    ctx.rect(frame.left, frame.top, frame.right - frame.left, frame.bottom - frame.top)
    ctx.clip()
    drawGaps(pen, gaps)
    if (scene.under) this.#drawAround(pen, scene, scene.under)
    if (scene.previous) this.#drawPicture(pen, scene, scene.previous, strength * (1 - scene.swap))
    if (scene.current) this.#drawPicture(pen, scene, scene.current, strength * scene.swap)
    drawEdges(pen, first, last)
    drawGapLabels(pen, gaps, (range) =>
      joinExtents(
        scene.current && priceExtent(scene.current.candles, range),
        scene.under && priceExtent(scene.under.candles, range),
      ),
    )
    ctx.restore()
    drawBorder(pen, axes, scene.solidity)
    drawLabels(pen, axes)
    return pen
  }

  /** Coarser data, only where the current picture does not reach. */
  #drawAround(pen: Pen, scene: Scene, picture: Picture): void {
    const { ctx, frame } = pen
    ctx.save()
    if (scene.current) {
      const from = Math.min(Math.max(pen.x(scene.current.range.from), frame.left), frame.right)
      const to = Math.min(Math.max(pen.x(scene.current.range.to), frame.left), frame.right)
      const height = frame.bottom - frame.top
      ctx.beginPath()
      ctx.rect(frame.left, frame.top, from - frame.left, height)
      ctx.rect(to, frame.top, frame.right - to, height)
      ctx.clip()
    }
    this.#drawPicture(pen, scene, picture, STAND_IN)
    ctx.restore()
  }

  #drawPicture(pen: Pen, scene: Scene, picture: Picture, alpha: number): void {
    const { candles, trades, cells, dots } = picture
    drawVolume(pen, candles, scene.volumePeak, alpha)
    if (cells) {
      const { rows, height } = this.#footprint.rows(cells, pen.y(0) - pen.y(1))
      drawFootprint(pen, candles, rows, height, alpha)
      return
    }
    drawCandles(pen, candles, alpha * (1 - dots))
    if (!trades) return
    drawPath(pen, trades, this.#info.gaps, alpha * dots * 0.55)
    drawDots(pen, trades, {
      reference: picture.dotReference,
      scale: picture.dotScale,
      alpha: alpha * dots * 0.9,
    })
  }
}
