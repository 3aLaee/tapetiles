import type { Point } from '../data/select'
import { releaseVelocity, type Sample } from '../view/motion'

export interface PointerActions {
  /** Moves the view with the pointer. `dx` is in pixels, `scale` above 1 spreads the view out. */
  drag(dx: number, scale: number, x: number): void
  /** The pointer let go while moving at `velocity` pixels per millisecond. */
  release(velocity: number): void
  zoom(factor: number, x: number): void
  /** Turning a horizontal wheel or a sideways swipe on a trackpad. */
  scroll(dx: number): void
  /** The pointer rests on a point, or on nothing. */
  inspect(point: Point | null): void
  /** A drag or pinch began or ended. */
  hold(active: boolean): void
}

const TAP_SLOP = 6
const LONG_PRESS = 380
const DOUBLE_TAP = 320
const DOUBLE_TAP_REACH = 30
const LINE_HEIGHT = 16
const WHEEL_RATE = 0.0024
const PINCH_RATE = 0.012
const LARGEST_WHEEL = 240
const TAP_ZOOM = 0.4

/** Turns mouse, pen, touch and wheel events on the chart into a few plain actions. */
export function listenToPointer(canvas: HTMLCanvasElement, actions: PointerActions): void {
  const down = new Map<number, Point>()
  let samples: Sample[] = []
  let origin: Point = { x: 0, y: 0 }
  let mode: 'idle' | 'pressed' | 'drag' | 'pinch' | 'inspect' = 'idle'
  let press: ReturnType<typeof setTimeout> | undefined
  let lastTap: { time: number; at: Point } | null = null

  const pointOf = (event: MouseEvent): Point => ({ x: event.offsetX, y: event.offsetY })

  const enter = (next: typeof mode): void => {
    clearTimeout(press)
    const wasHeld = mode === 'drag' || mode === 'pinch'
    const isHeld = next === 'drag' || next === 'pinch'
    mode = next
    canvas.classList.toggle('dragging', isHeld)
    if (wasHeld !== isHeld) actions.hold(isHeld)
  }

  canvas.addEventListener('pointerdown', (event) => {
    if (event.pointerType === 'mouse' && event.button !== 0) return
    canvas.setPointerCapture(event.pointerId)
    const point = pointOf(event)
    down.set(event.pointerId, point)
    if (down.size > 1) {
      enter('pinch')
      actions.inspect(null)
      return
    }
    origin = point
    samples = [{ time: event.timeStamp, x: point.x }]
    enter('pressed')
    if (event.pointerType !== 'mouse') {
      press = setTimeout(() => {
        enter('inspect')
        actions.inspect(origin)
      }, LONG_PRESS)
    }
  })

  canvas.addEventListener('pointermove', (event) => {
    const point = pointOf(event)
    const before = down.get(event.pointerId)
    if (!before) {
      if (event.pointerType === 'mouse') actions.inspect(point)
      return
    }
    if (mode === 'pinch') {
      const other = [...down].find(([id]) => id !== event.pointerId)?.[1]
      down.set(event.pointerId, point)
      if (other) pinch(before, point, other)
      return
    }
    down.set(event.pointerId, point)
    if (mode === 'inspect') {
      actions.inspect(point)
      return
    }
    if (mode === 'pressed' && Math.hypot(point.x - origin.x, point.y - origin.y) > TAP_SLOP) {
      enter('drag')
      actions.drag(point.x - origin.x, 1, point.x)
    } else if (mode === 'drag') {
      actions.drag(point.x - before.x, 1, point.x)
    }
    if (mode === 'drag') {
      samples.push({ time: event.timeStamp, x: point.x })
      if (samples.length > 40) samples = samples.slice(-20)
      if (event.pointerType === 'mouse') actions.inspect(point)
    }
  })

  const pinch = (before: Point, after: Point, other: Point): void => {
    const was = Math.max(Math.hypot(before.x - other.x, before.y - other.y), 10)
    const now = Math.max(Math.hypot(after.x - other.x, after.y - other.y), 10)
    actions.drag((after.x - before.x) / 2, was / now, (after.x + other.x) / 2)
  }

  const finish = (event: PointerEvent, cancelled: boolean): void => {
    if (!down.delete(event.pointerId)) return
    const [left] = down.values()
    if (left) {
      // The remaining finger carries on as a drag from where it is now.
      origin = left
      samples = []
      enter('drag')
      return
    }
    const ended = mode
    enter('idle')
    if (cancelled) return
    const point = pointOf(event)
    if (ended === 'drag') actions.release(releaseVelocity(samples, event.timeStamp))
    if (ended === 'pressed') tap(point, event)
  }

  const tap = (point: Point, event: PointerEvent): void => {
    const again =
      lastTap !== null &&
      event.timeStamp - lastTap.time < DOUBLE_TAP &&
      Math.hypot(point.x - lastTap.at.x, point.y - lastTap.at.y) < DOUBLE_TAP_REACH
    lastTap = again ? null : { time: event.timeStamp, at: point }
    if (again) actions.zoom(TAP_ZOOM, point.x)
    else actions.inspect(point)
  }

  canvas.addEventListener('pointerup', (event) => finish(event, false))
  canvas.addEventListener('pointercancel', (event) => finish(event, true))
  canvas.addEventListener('pointerleave', (event) => {
    if (event.pointerType === 'mouse' && down.size === 0) actions.inspect(null)
  })

  canvas.addEventListener(
    'wheel',
    (event) => {
      event.preventDefault()
      const unit =
        event.deltaMode === WheelEvent.DOM_DELTA_LINE
          ? LINE_HEIGHT
          : event.deltaMode === WheelEvent.DOM_DELTA_PAGE
            ? canvas.clientHeight
            : 1
      const limit = (delta: number): number =>
        Math.min(Math.max(delta * unit, -LARGEST_WHEEL), LARGEST_WHEEL)
      const [dx, dy] =
        event.shiftKey && event.deltaX === 0
          ? [limit(event.deltaY), 0]
          : [limit(event.deltaX), limit(event.deltaY)]
      // Browsers report a trackpad pinch as a wheel turn with the control key held.
      if (event.ctrlKey) actions.zoom(Math.exp(dy * PINCH_RATE), event.offsetX)
      else if (Math.abs(dx) > Math.abs(dy)) actions.scroll(dx)
      else if (dy !== 0) actions.zoom(Math.exp(dy * WHEEL_RATE), event.offsetX)
    },
    { passive: false },
  )
}
