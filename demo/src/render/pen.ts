import type { Extent } from '../data/select'
import { type Interval, spanOf } from '../view/transform'
import type { Frame } from './frame'
import type { Palette } from './palette'

/** Everything a drawing function needs: the canvas and the mapping from data to pixels. */
export interface Pen {
  readonly ctx: CanvasRenderingContext2D
  readonly palette: Palette
  readonly frame: Frame
  readonly view: Interval
  /** Pixels per millisecond. */
  readonly scale: number
  x(time: number): number
  /** The moment drawn at `x`, the reverse of `x(time)`. */
  time(x: number): number
  y(price: number): number
  /** Whether `y` means anything. Before the first data arrives there is no price range. */
  readonly priced: boolean
  /** Rounds to a device pixel, which keeps thin lines sharp. */
  crisp(value: number): number
  /** The thinnest line the screen can show. */
  readonly hairline: number
}

export function createPen(
  ctx: CanvasRenderingContext2D,
  ratio: number,
  palette: Palette,
  frame: Frame,
  view: Interval,
  prices: Extent | null,
): Pen {
  const scale = (frame.right - frame.left) / spanOf(view)
  const { low, high } = prices ?? { low: 0, high: 1 }
  const perPrice = (frame.priceBottom - frame.top) / (high - low)
  return {
    ctx,
    palette,
    frame,
    view,
    scale,
    x: (time) => frame.left + (time - view.from) * scale,
    time: (x) => view.from + (x - frame.left) / scale,
    y: (price) => frame.priceBottom - (price - low) * perPrice,
    priced: prices !== null,
    crisp: (value) => Math.round(value * ratio) / ratio,
    hairline: Math.max(1, Math.round(ratio)) / ratio,
  }
}

export function setFont(pen: Pick<Pen, 'ctx' | 'palette'>, size: number, weight = 400): void {
  pen.ctx.font = `${weight} ${size}px ${pen.palette.family}`
}
