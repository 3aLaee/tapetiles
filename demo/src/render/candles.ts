import type { Bars } from 'tapetiles'
import { at } from '../columns'
import { visible } from '../data/select'
import type { Pen } from './pen'

interface Column {
  readonly left: number
  readonly width: number
}

const BODY_SHARE = 0.72
/** Below this width a candle is a single stroke from low to high. */
const STROKE_WIDTH = 3

function columnOf(pen: Pen, bars: Bars, index: number): Column {
  const start = pen.x(at(bars.time, index))
  const full = bars.step * pen.scale
  if (full < STROKE_WIDTH) {
    const left = pen.crisp(start)
    return { left, width: Math.max(pen.crisp(start + full) - left, pen.hairline) }
  }
  const left = pen.crisp(start + (full * (1 - BODY_SHARE)) / 2)
  return { left, width: Math.max(pen.crisp(full * BODY_SHARE), 2 * pen.hairline) }
}

const between = (value: number, low: number, high: number): number =>
  Math.min(Math.max((value - low) / (high - low), 0), 1)

/**
 * Rising candles are hollow and falling ones solid once there is room, so direction does not
 * depend on colour. Very wide bodies turn pale, because they only appear as stand-ins while
 * finer data loads.
 */
export function drawCandles(pen: Pen, bars: Bars, alpha: number): void {
  if (alpha <= 0) return
  const { ctx, palette, hairline } = pen
  const { start, end } = visible(bars, pen.view)
  const full = bars.step * pen.scale
  const strokesOnly = full < STROKE_WIDTH
  const body = full * BODY_SHARE
  const pale = 1 - 0.85 * between(body, 40, 200)
  const hollow = between(body, 5, 9)
  const outline = Math.min(1.5, Math.max(hairline, body / 6))

  for (const rising of [true, false]) {
    const wicks = new Path2D()
    const bodies = new Path2D()
    for (let i = start; i < end; i++) {
      const open = at(bars.open, i)
      const close = at(bars.close, i)
      if (close >= open !== rising) continue
      const { left, width } = columnOf(pen, bars, i)
      const high = pen.crisp(pen.y(at(bars.high, i)))
      const low = Math.max(pen.crisp(pen.y(at(bars.low, i))), high + hairline)
      if (strokesOnly) {
        wicks.rect(left, high, width, low - high)
        continue
      }
      const top = pen.crisp(pen.y(Math.max(open, close)))
      const bottom = Math.max(pen.crisp(pen.y(Math.min(open, close))), top + hairline)
      const middle = pen.crisp(left + width / 2 - hairline / 2)
      if (top > high) wicks.rect(middle, high, hairline, top - high)
      if (low > bottom) wicks.rect(middle, bottom, hairline, low - bottom)
      bodies.rect(left, top, width, bottom - top)
    }
    ctx.globalAlpha = alpha
    ctx.fillStyle = rising ? palette.buy : palette.sell
    ctx.fill(wicks)
    if (rising && hollow > 0) {
      ctx.globalAlpha = alpha * pale * (1 - hollow)
      ctx.fill(bodies)
      ctx.globalAlpha = alpha * hollow
      ctx.save()
      // Clipping keeps the outline inside the body, so hollow and solid candles are equally wide.
      ctx.clip(bodies)
      ctx.strokeStyle = palette.buy
      ctx.lineWidth = outline * 2
      ctx.stroke(bodies)
      ctx.restore()
    } else {
      ctx.globalAlpha = alpha * pale
      ctx.fill(bodies)
    }
  }
  ctx.globalAlpha = 1
}

/** Volume below the price area, split by who crossed the spread. */
export function drawVolume(pen: Pen, bars: Bars, peak: number, alpha: number): void {
  if (alpha <= 0 || peak <= 0) return
  const { ctx, palette, frame, hairline } = pen
  const { start, end } = visible(bars, pen.view)
  const height = frame.bottom - frame.volumeTop
  const parts = [
    { values: bars.volumeSell, colour: palette.sell },
    { values: bars.volumeBuy, colour: palette.buy },
    { values: bars.volumeUnknown, colour: palette.unknown },
  ]
  const base = new Float64Array(end - start)
  const pale = 1 - 0.85 * between(bars.step * pen.scale * BODY_SHARE, 40, 200)
  ctx.globalAlpha = alpha * 0.8 * pale
  for (const { values, colour } of parts) {
    ctx.fillStyle = colour
    ctx.beginPath()
    for (let i = start; i < end; i++) {
      const from = at(base, i - start)
      const to = from + at(values, i)
      if (to === from) continue
      base[i - start] = to
      const { left, width } = columnOf(pen, bars, i)
      const top = pen.crisp(frame.bottom - (to / peak) * height)
      const bottom = pen.crisp(frame.bottom - (from / peak) * height)
      ctx.rect(left, top, width, Math.max(bottom - top, from === 0 ? hairline : 0))
    }
    ctx.fill()
  }
  ctx.globalAlpha = 1
}
