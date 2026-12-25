import type { Bars, Footprint } from 'tapetiles'
import { at } from '../columns'
import { type FootprintRow, mergeBins } from '../data/aggregate'
import { visible } from '../data/select'
import { formatRounded } from '../format'
import { binsPerRow } from '../view/crossover'
import { type Pen, setFont } from './pen'

const ROW_HEIGHT = 15
const TEXT_HEIGHT = 13
const TEXT_HALF_WIDTH = 34

/** Merges stored bins into rows tall enough to read, and remembers the last result. */
export class FootprintRows {
  #cells: Footprint | null = null
  #factor = 0
  #rows: FootprintRow[] = []

  rows(cells: Footprint, pixelsPerPrice: number): { rows: FootprintRow[]; height: number } {
    const factor = binsPerRow(cells.binSize * pixelsPerPrice, ROW_HEIGHT)
    if (cells !== this.#cells || factor !== this.#factor) {
      this.#cells = cells
      this.#factor = factor
      this.#rows = mergeBins(cells, factor)
    }
    return { rows: this.#rows, height: factor * cells.binSize }
  }
}

/**
 * Volume by price inside each bar. Volume sold into bids grows left from the middle and
 * volume bought from offers grows right, both on one scale across the screen. Volume with an
 * unknown side is shared equally between the two ends, so each row still shows its full length.
 */
export function drawFootprint(
  pen: Pen,
  bars: Bars,
  rows: readonly FootprintRow[],
  rowHeight: number,
  alpha: number,
): void {
  if (alpha <= 0) return
  const { ctx, palette, view, hairline } = pen
  const full = bars.step * pen.scale
  const half = full * 0.46
  const shown = rows.filter((row) => row.time + bars.step > view.from && row.time < view.to)
  const peak = shown.reduce(
    (most, row) => Math.max(most, Math.max(row.buy, row.sell) + row.unknown / 2),
    0,
  )
  const height = Math.abs(pen.y(0) - pen.y(rowHeight))
  const labelled = height >= TEXT_HEIGHT && half >= TEXT_HALF_WIDTH
  setFont(pen, 11)
  ctx.textBaseline = 'middle'

  for (const row of shown) {
    const middle = pen.crisp(pen.x(row.time) + full / 2)
    const top = pen.crisp(pen.y(row.price + rowHeight))
    const thick = Math.max(pen.crisp(pen.y(row.price)) - top - hairline, hairline)
    if (peak > 0) {
      ctx.globalAlpha = alpha * (labelled ? 0.42 : 0.85)
      const sold = (row.sell / peak) * half
      const bought = (row.buy / peak) * half
      const unknown = (row.unknown / 2 / peak) * half
      ctx.fillStyle = palette.sell
      ctx.fillRect(middle - hairline - sold, top, sold, thick)
      ctx.fillStyle = palette.buy
      ctx.fillRect(middle + hairline * 2, top, bought, thick)
      ctx.fillStyle = palette.unknown
      ctx.fillRect(middle - hairline - sold - unknown, top, unknown, thick)
      ctx.fillRect(middle + hairline * 2 + bought, top, unknown, thick)
    }
    if (labelled) {
      ctx.globalAlpha = alpha
      ctx.fillStyle = palette.ink
      ctx.textAlign = 'right'
      ctx.fillText(formatRounded(row.sell), middle - 5, top + thick / 2)
      ctx.textAlign = 'left'
      ctx.fillText(formatRounded(row.buy), middle + 6, top + thick / 2)
    }
  }

  ctx.globalAlpha = alpha
  ctx.fillStyle = palette.ink
  const { start, end } = visible(bars, view)
  for (let i = start; i < end; i++) {
    const middle = pen.crisp(pen.x(at(bars.time, i)) + full / 2)
    const high = pen.crisp(pen.y(at(bars.high, i)))
    const low = pen.crisp(pen.y(at(bars.low, i)))
    ctx.fillRect(middle, high, hairline, Math.max(low - high, hairline))
    ctx.fillRect(middle - 5, pen.crisp(pen.y(at(bars.open, i))), 5, hairline * 2)
    ctx.fillRect(middle, pen.crisp(pen.y(at(bars.close, i))), 6, hairline * 2)
  }
  ctx.globalAlpha = 1
}
