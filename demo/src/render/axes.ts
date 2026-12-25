import type { Extent } from '../data/select'
import { formatPrice } from '../format'
import { NO_PRICES, type PriceScale, priceScale, type TimeScale, timeScale } from '../view/ticks'
import { type Frame, plotWidth } from './frame'
import { BORDER, LABEL_GAP, LABEL_SIZE } from './label-column'
import type { Palette } from './palette'
import { type Pen, setFont } from './pen'

const PRICE_GAP = 44
const NARROW_PLOT = 500

export interface Axes {
  readonly time: TimeScale
  readonly price: PriceScale
}

export function timeAxis(pen: Pen): TimeScale {
  const width = plotWidth(pen.frame)
  return timeScale(pen.view, width, width < NARROW_PLOT ? 64 : 96)
}

export function priceAxis(prices: Extent | null, frame: Frame, priceDecimals: number): PriceScale {
  if (!prices) return NO_PRICES
  const height = frame.priceBottom - frame.top
  return priceScale(prices.low, prices.high, height, PRICE_GAP, priceDecimals)
}

/** Width of the longest price label at full size. */
export function longestLabel(
  ctx: CanvasRenderingContext2D,
  palette: Palette,
  { ticks, decimals }: PriceScale,
): number {
  setFont({ ctx, palette }, LABEL_SIZE)
  return Math.max(0, ...ticks.map((tick) => ctx.measureText(formatPrice(tick, decimals)).width))
}

export function drawGrid(pen: Pen, axes: Axes): void {
  const { ctx, frame, palette, hairline, crisp } = pen
  ctx.fillStyle = palette.line
  for (const tick of axes.time.ticks) {
    ctx.fillRect(crisp(pen.x(tick.time)), frame.top, hairline, frame.bottom - frame.top)
  }
  for (const tick of axes.price.ticks) {
    ctx.fillRect(frame.left, crisp(pen.y(tick)), plotWidth(frame), hairline)
  }
}

/**
 * The chart's frame: a border of alternating stretches along both axes, as on a nautical
 * chart. Its dark stretches are only inked in fully once the data above is the final answer,
 * so `solidity` below 1 marks what is shown as provisional.
 */
export function drawBorder(pen: Pen, axes: Axes, solidity: number): void {
  const { ctx, frame, palette, hairline, crisp } = pen
  const { left, right, top, bottom, priceBottom } = frame
  const outer = { right: crisp(right + BORDER), bottom: crisp(bottom + BORDER) }

  ctx.fillStyle = palette.ink
  ctx.globalAlpha = 0.18 + 0.82 * solidity
  for (const { from, to, dark } of axes.time.graduations) {
    if (!dark) continue
    const start = crisp(Math.max(pen.x(from), left))
    ctx.fillRect(start, bottom, crisp(Math.min(pen.x(to), right)) - start, BORDER)
  }
  for (const { from, to, dark } of axes.price.graduations) {
    if (!dark) continue
    const start = crisp(Math.max(pen.y(to), top))
    ctx.fillRect(right, start, BORDER, crisp(Math.min(pen.y(from), priceBottom)) - start)
  }
  ctx.globalAlpha = 1

  ctx.fillRect(left, top, outer.right - left, hairline)
  ctx.fillRect(left, top, hairline, outer.bottom - top)
  ctx.fillRect(left, bottom, outer.right - left, hairline)
  ctx.fillRect(left, outer.bottom - hairline, outer.right - left, hairline)
  ctx.fillRect(right, top, hairline, outer.bottom - top)
  ctx.fillRect(outer.right - hairline, top, hairline, outer.bottom - top)
}

export function drawLabels(pen: Pen, axes: Axes): void {
  const { ctx, frame, palette } = pen
  setFont(pen, frame.labelSize)
  ctx.fillStyle = palette.inkSoft
  ctx.textBaseline = 'middle'
  ctx.textAlign = 'left'
  for (const tick of axes.price.ticks) {
    const label = formatPrice(tick, axes.price.decimals)
    ctx.fillText(label, frame.right + BORDER + LABEL_GAP, pen.y(tick) + 0.5)
  }
  ctx.textBaseline = 'top'
  ctx.textAlign = 'center'
  for (const tick of axes.time.ticks) {
    setFont(pen, LABEL_SIZE, tick.begins ? 600 : 400)
    const x = pen.x(tick.time)
    if (x < ctx.measureText(tick.label).width / 2) continue
    ctx.fillStyle = tick.begins ? palette.ink : palette.inkSoft
    ctx.fillText(tick.label, x, frame.bottom + BORDER + 7)
  }
}
