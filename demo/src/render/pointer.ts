import { type Bars, type Gap, Side, type Trades } from 'tapetiles'
import { at } from '../columns'
import { barAt, type Point, tradeAt } from '../data/select'
import { formatCrosshairPrice, type PriceDigits } from '../format'
import { clockFor, formatClock, formatDate } from '../time'
import { dotRadius } from '../view/crossover'
import { spanOf } from '../view/transform'
import type { Picture } from './compositor'
import { plotWidth } from './frame'
import { BORDER } from './label-column'
import { type Pen, setFont } from './pen'
import type { Surface } from './renderer'

/** What the pointer is on. */
export type Hit =
  | { readonly kind: 'bar'; readonly bars: Bars; readonly index: number }
  | {
      readonly kind: 'trade'
      readonly trades: Trades
      readonly index: number
      /** Radius of its dot on screen. */
      readonly radius: number
    }
  | { readonly kind: 'gap'; readonly gap: Gap }
  | { readonly kind: 'empty' }

const REACH = 28
const LABEL_HEIGHT = 20
const LABEL_PADDING = 6

export function hitTest(
  pen: Pen,
  picture: Picture | null,
  gaps: readonly Gap[],
  point: Point,
): Hit {
  const time = pen.time(point.x)
  if (picture?.trades && !picture.cells && picture.dots > 0.5) {
    const on = {
      view: pen.view,
      width: plotWidth(pen.frame),
      yOf: (price: number) => pen.y(price),
    }
    const local = { x: point.x - pen.frame.left, y: point.y }
    const index = tradeAt(picture.trades, on, local, REACH)
    if (index >= 0) {
      const { trades, dotReference, dotScale } = picture
      const radius = dotRadius(at(trades.qty, index), dotReference, dotScale)
      return { kind: 'trade', trades, index, radius }
    }
  } else if (picture) {
    const index = barAt(picture.candles, time)
    if (index >= 0) return { kind: 'bar', bars: picture.candles, index }
  }
  const gap = gaps.find((candidate) => time >= candidate.from && time < candidate.to)
  return gap ? { kind: 'gap', gap } : { kind: 'empty' }
}

/** Draws the crosshair on its own canvas, so moving the pointer never redraws the chart. */
export function drawPointer(
  surface: Surface,
  pen: Pen,
  hit: Hit,
  point: Point,
  digits: PriceDigits,
): void {
  surface.clear()
  const { ctx } = surface
  const over: Pen = { ...pen, ctx }
  const { frame, palette, hairline, crisp } = over
  const target = snap(over, hit, point)

  ctx.fillStyle = palette.ink
  ctx.globalAlpha = 0.55
  ctx.fillRect(crisp(target.x), frame.top, hairline, frame.bottom - frame.top)
  if (target.y <= frame.priceBottom) {
    ctx.fillRect(frame.left, crisp(target.y), plotWidth(frame), hairline)
  }
  ctx.globalAlpha = 1

  if (hit.kind === 'trade') ring(over, at(hit.trades.side, hit.index), hit.radius, target)

  setFont(over, 12, 600)
  if (pen.priced && target.y <= frame.priceBottom) {
    const perPrice = pen.y(0) - pen.y(1)
    const price = (pen.y(0) - target.y) / perPrice
    const left = frame.right + BORDER + 1
    const text = formatCrosshairPrice(
      price,
      digits,
      (whole) => left + labelWidth(over, whole) <= surface.width,
    )
    // A label wider than its column reaches into the chart, so that no digit is cut off.
    const fitting = Math.min(left, surface.width - labelWidth(over, text))
    drawLabel(over, text, fitting, target.y - LABEL_HEIGHT / 2)
  }
  const span = spanOf(pen.view)
  const time = pen.time(target.x)
  const text = `${formatDate(time)}, ${formatClock(time, clockFor(span))}`
  const width = labelWidth(over, text)
  const left = Math.min(Math.max(target.x - width / 2, frame.left), frame.right - width)
  drawLabel(over, text, left, frame.bottom + BORDER + 1)
}

/** The crosshair locks onto what it reads, so the lines and the numbers always agree. */
function snap(pen: Pen, hit: Hit, point: Point): Point {
  if (hit.kind === 'trade') {
    const { trades, index } = hit
    return { x: pen.x(at(trades.time, index)), y: pen.y(at(trades.price, index)) }
  }
  if (hit.kind === 'bar') {
    const middle = pen.x(at(hit.bars.time, hit.index) + hit.bars.step / 2)
    const inside = middle >= pen.frame.left && middle <= pen.frame.right
    return { x: inside ? middle : point.x, y: point.y }
  }
  return point
}

function ring(pen: Pen, side: number, radius: number, target: Point): void {
  const { ctx, palette } = pen
  ctx.beginPath()
  ctx.arc(target.x, target.y, radius + 4, 0, Math.PI * 2)
  ctx.lineWidth = 2
  ctx.strokeStyle =
    side === Side.Buy ? palette.buy : side === Side.Sell ? palette.sell : palette.unknown
  ctx.stroke()
}

const labelWidth = (pen: Pen, text: string): number =>
  pen.ctx.measureText(text).width + 2 * LABEL_PADDING

function drawLabel(pen: Pen, text: string, left: number, top: number): void {
  const { ctx, palette } = pen
  ctx.fillStyle = palette.ink
  ctx.fillRect(left, top, labelWidth(pen, text), LABEL_HEIGHT)
  ctx.fillStyle = palette.paper
  ctx.textAlign = 'left'
  ctx.textBaseline = 'middle'
  ctx.fillText(text, left + LABEL_PADDING, top + LABEL_HEIGHT / 2 + 0.5)
}
