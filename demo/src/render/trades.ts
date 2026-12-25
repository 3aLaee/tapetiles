import { type Gap, Side, type Trades } from 'tapetiles'
import { at } from '../columns'
import { visible } from '../data/select'
import { dotRadius } from '../view/crossover'
import type { Pen } from './pen'

export interface DotStyle {
  /** Quantity of a typical large trade in the loaded data. */
  readonly reference: number
  /** Radius for a trade of that size. */
  readonly scale: number
  readonly alpha: number
}

/** Above this many dots, outlines would cost time and add only noise. */
const MOST_OUTLINED = 2_000

const SIDES = [Side.Unknown, Side.Sell, Side.Buy] as const

/** The last traded price as steps, broken wherever a declared gap means it is not known. */
export function drawPath(pen: Pen, trades: Trades, gaps: readonly Gap[], alpha: number): void {
  const { ctx } = pen
  const { start, end } = visible(trades, pen.view)
  const first = Math.max(start - 1, 0)
  const last = Math.min(end + 1, trades.time.length)
  if (alpha <= 0 || last - first < 2) return
  let gap = 0
  ctx.beginPath()
  ctx.moveTo(pen.x(at(trades.time, first)), pen.y(at(trades.price, first)))
  for (let i = first + 1; i < last; i++) {
    const time = at(trades.time, i)
    const x = pen.x(time)
    const y = pen.y(at(trades.price, i))
    const before = at(trades.time, i - 1)
    while (gap < gaps.length && (gaps[gap] as Gap).to <= before) gap++
    const next = gaps[gap]
    if (next && next.from < time && next.to > before) {
      ctx.moveTo(x, y)
      continue
    }
    ctx.lineTo(x, pen.y(at(trades.price, i - 1)))
    ctx.lineTo(x, y)
  }
  ctx.globalAlpha = alpha
  ctx.strokeStyle = pen.palette.inkSoft
  ctx.lineWidth = pen.hairline
  ctx.stroke()
  ctx.globalAlpha = 1
}

export function drawDots(pen: Pen, trades: Trades, style: DotStyle): void {
  if (style.alpha <= 0) return
  const { ctx, palette } = pen
  // A dot just outside the plot still reaches into it.
  const reach = 20 / pen.scale
  const near = { from: pen.view.from - reach, to: pen.view.to + reach }
  const { start, end } = visible(trades, near)
  const colours = {
    [Side.Unknown]: palette.unknown,
    [Side.Sell]: palette.sell,
    [Side.Buy]: palette.buy,
  }
  const outlined = end - start <= MOST_OUTLINED
  ctx.globalAlpha = style.alpha
  ctx.strokeStyle = palette.paper
  ctx.lineWidth = 1
  for (const side of SIDES) {
    ctx.beginPath()
    for (let i = start; i < end; i++) {
      if (at(trades.side, i) !== side) continue
      const x = pen.x(at(trades.time, i))
      const y = pen.y(at(trades.price, i))
      const radius = dotRadius(at(trades.qty, i), style.reference, style.scale)
      if (radius < 1.5) {
        ctx.rect(x - radius, y - radius, radius * 2, radius * 2)
      } else {
        ctx.moveTo(x + radius, y)
        ctx.arc(x, y, radius, 0, Math.PI * 2)
      }
    }
    ctx.fillStyle = colours[side]
    ctx.fill()
    if (outlined) ctx.stroke()
  }
  ctx.globalAlpha = 1
}
