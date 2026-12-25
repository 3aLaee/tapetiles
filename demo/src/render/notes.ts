import type { Gap } from 'tapetiles'
import { type Extent, gapsIn } from '../data/select'
import { formatClock, formatDate, formatInterval } from '../time'
import { type Interval, spanOf } from '../view/transform'
import { type Pen, setFont } from './pen'

const HATCH = 9
const NARROWEST_BAND = 3
const LONGEST_NOTE = 60

export const gapTitle = (gap: Gap): string =>
  gap.kind === 'halt' ? 'Trading halted' : 'Data missing'

/**
 * Declared gaps as hatched bands. Halts lean one way and missing data the other. The hatch is
 * tied to time, so it moves with the chart.
 */
export function drawGaps(pen: Pen, gaps: readonly Gap[]): void {
  const { ctx, frame, palette, hairline } = pen
  for (const gap of gapsIn(gaps, pen.view)) {
    const start = pen.x(gap.from)
    const left = Math.max(start, frame.left)
    const right = Math.min(Math.max(pen.x(gap.to), start + NARROWEST_BAND), frame.right)
    const height = frame.bottom - frame.top
    ctx.save()
    ctx.beginPath()
    ctx.rect(left, frame.top, right - left, height)
    ctx.clip()
    ctx.fillStyle = palette.note
    ctx.globalAlpha = 0.07
    ctx.fillRect(left, frame.top, right - left, height)
    ctx.globalAlpha = 0.45
    ctx.strokeStyle = palette.note
    ctx.lineWidth = hairline
    ctx.beginPath()
    const lean = gap.kind === 'halt' ? height : -height
    const phase = (((start - left) % HATCH) + HATCH) % HATCH
    for (let x = left + phase - height - HATCH; x < right + height; x += HATCH) {
      ctx.moveTo(x, frame.bottom)
      ctx.lineTo(x + lean, frame.top)
    }
    ctx.stroke()
    ctx.globalAlpha = 1
    ctx.fillStyle = palette.note
    ctx.fillRect(pen.crisp(start), frame.top, hairline, height)
    ctx.fillRect(pen.crisp(right) - hairline, frame.top, hairline, height)
    ctx.restore()
  }
}

/**
 * Names each gap in view. The label sits inside its band when it fits, or beside it, and moves
 * to the bottom when it would cover prices. `prices` gives their range over a stretch of time.
 */
export function drawGapLabels(
  pen: Pen,
  gaps: readonly Gap[],
  prices: (range: Interval) => Extent | null,
): void {
  const { ctx, frame, palette } = pen
  let free = frame.left
  for (const gap of gapsIn(gaps, pen.view)) {
    const note = gap.note && gap.note.length <= LONGEST_NOTE ? gap.note : null
    const lines = [gapTitle(gap), ...(note ? [note] : []), `${formatInterval(gap)} UTC`]
    setFont(pen, 12, 600)
    const widths = lines.map((line) => ctx.measureText(line).width)
    const width = Math.max(...widths) + 16
    const height = lines.length * 16 + 10
    const left = Math.max(pen.x(gap.from), frame.left)
    const right = Math.min(pen.x(gap.to), frame.right)
    const fits = right - left >= width + 16
    const beside = right + 6 + width <= frame.right ? right + 6 : left - width - 6
    const x = fits ? (left + right - width) / 2 : beside
    if (x < free || x + width > frame.right) continue
    free = x + width
    const under = prices({ from: pen.time(x), to: pen.time(x + width) })
    const crowded = under !== null && pen.y(under.high) < frame.top + 10 + height
    const y = crowded ? frame.priceBottom - height : frame.top + 10
    ctx.fillStyle = palette.paper
    ctx.fillRect(x, y, width, height)
    ctx.textAlign = 'left'
    ctx.textBaseline = 'top'
    ctx.fillStyle = palette.note
    lines.forEach((line, index) => {
      setFont(pen, 12, index === 0 ? 600 : 400)
      ctx.fillText(line, x + 8, y + 6 + index * 16)
    })
  }
}

/** Marks where the dataset begins and ends, so empty space beyond is not read as a quiet market. */
export function drawEdges(pen: Pen, first: number, last: number): void {
  const { ctx, frame, palette, hairline } = pen
  const clock = (time: number): string =>
    spanOf(pen.view) > 86_400_000 ? '' : `, ${formatClock(time, 'minute')} UTC`
  setFont(pen, 12)
  ctx.textBaseline = 'bottom'
  const edges = [
    { time: first, text: `Data starts ${formatDate(first)}${clock(first)}`, side: -1 },
    { time: last, text: `Data ends ${formatDate(last)}${clock(last)}`, side: 1 },
  ]
  for (const { time, text, side } of edges) {
    const x = pen.crisp(pen.x(time))
    if (x < frame.left || x > frame.right) continue
    const room = side < 0 ? x - frame.left : frame.right - x
    if (room < 40) continue
    ctx.fillStyle = palette.inkSoft
    ctx.fillRect(x, frame.top, hairline, frame.bottom - frame.top)
    if (ctx.measureText(text).width + 16 > room) continue
    ctx.textAlign = side < 0 ? 'right' : 'left'
    ctx.fillText(text, x + side * 8, frame.volumeTop - 6)
  }
}
