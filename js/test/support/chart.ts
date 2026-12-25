import type { ConnectOptions } from '../../src/lightweight-charts.js'

interface Point {
  time: number
  [field: string]: number
}

/**
 * Behaves like the time scale of lightweight-charts 5.4 where that matters to the adapter:
 * new data keeps the distance to the last bar, a range is applied only on the next frame,
 * a drag remembers the position it started from, and every change is reported at once.
 */
export class FakeChart {
  data: Point[] = []
  volume: Point[] = []
  /** How often the candles were replaced. */
  draws = 0
  width = 1200
  barSpacing = 6
  rightOffset = 0
  private dragStart: number | null = null
  private pending: { from: number; to: number } | null = null
  private frames: (() => void)[] = []
  private readonly listeners = new Set<() => void>()
  private readonly window = new EventTarget()
  private readonly page = Object.assign(new EventTarget(), { defaultView: this.window })
  private readonly element = Object.assign(new EventTarget(), { ownerDocument: this.page })

  readonly requestFrame = (callback: () => void): void => {
    this.frames.push(callback)
  }

  get options(): Pick<Required<ConnectOptions>, 'chart' | 'candles' | 'volume'> {
    const timeScale = {
      width: () => this.width,
      options: () => ({ minBarSpacing: 0.5 }),
      getVisibleLogicalRange: () => this.range,
      setVisibleLogicalRange: (range: { from: number; to: number }) => {
        if (range.from > range.to) throw new Error('The from index cannot be after the to index.')
        this.pending = range
      },
      subscribeVisibleLogicalRangeChange: (listener: () => void) => this.listeners.add(listener),
      unsubscribeVisibleLogicalRangeChange: (listener: () => void) =>
        this.listeners.delete(listener),
      subscribeSizeChange: () => {},
      unsubscribeSizeChange: () => {},
    }
    const chart = { chartElement: () => this.element, timeScale: () => timeScale }
    const candles = {
      setData: (data: Point[]) => {
        this.data = data
        this.draws++
        this.report()
      },
    }
    const volume = {
      setData: (data: Point[]) => {
        this.volume = data
      },
    }
    return { chart, candles, volume } as unknown as Required<ConnectOptions>
  }

  get range(): { from: number; to: number } | null {
    if (this.data.length === 0) return null
    const to = this.data.length - 1 + this.rightOffset
    return { from: to - this.width / this.barSpacing + 1, to }
  }

  /** Seconds at the left and right edge of the chart. */
  get edges(): [from: number, to: number] {
    const { from, to } = this.range as { from: number; to: number }
    return [this.timeAt(from), this.timeAt(to + 1)]
  }

  get step(): number {
    const steps = this.data.slice(1).map(({ time }, i) => time - (this.data[i]?.time as number))
    return Math.min(...steps)
  }

  get listening(): boolean {
    return this.listeners.size > 0
  }

  frame(): void {
    if (this.pending) {
      const { from, to } = this.pending
      this.pending = null
      this.setSpacing(this.width / (to - from + 1))
      this.rightOffset = to - (this.data.length - 1)
      this.clamp()
      this.report()
    }
    for (const callback of this.frames.splice(0)) callback()
  }

  /** Turns the wheel over a point, given as a share of the width. */
  zoom(factor: number, at: number): void {
    const { to } = this.range as { to: number }
    const anchor = to - ((1 - at) * this.width) / this.barSpacing
    this.setSpacing(this.barSpacing * factor)
    this.rightOffset = anchor + ((1 - at) * this.width) / this.barSpacing - (this.data.length - 1)
    this.clamp()
    this.report()
  }

  press(): void {
    this.dragStart = this.rightOffset
    this.element.dispatchEvent(pointer('pointerdown'))
  }

  /** @param pixels distance from where the drag started, to the right when positive. */
  drag(pixels: number): void {
    this.rightOffset = (this.dragStart as number) - pixels / this.barSpacing
    this.clamp()
    this.report()
  }

  release(): void {
    this.dragStart = null
    this.page.dispatchEvent(pointer('pointerup'))
  }

  /** The browser takes the pointer over, for example to scroll the page. */
  cancel(): void {
    this.page.dispatchEvent(pointer('pointercancel'))
  }

  /** @param buttons what is pressed while the pointer moves, 1 for the left button. */
  move(buttons: number): void {
    this.page.dispatchEvent(pointer('pointermove', buttons))
  }

  blur(): void {
    this.window.dispatchEvent(new Event('blur'))
  }

  private timeAt(position: number): number {
    const bar = Math.min(Math.max(Math.floor(position), 0), this.data.length - 1)
    return (this.data[bar]?.time as number) + (position - bar) * this.step
  }

  private setSpacing(spacing: number): void {
    this.barSpacing = Math.min(Math.max(spacing, 0.5), this.width / 2)
  }

  /** Two bars always stay in view. */
  private clamp(): void {
    const lowest = 2 - this.data.length
    const highest = this.width / this.barSpacing - 2
    this.rightOffset = Math.min(Math.max(this.rightOffset, lowest), highest)
  }

  private report(): void {
    for (const listener of this.listeners) listener()
  }
}

function pointer(type: string, buttons = 0): Event {
  return Object.assign(new Event(type), { pointerId: 1, buttons })
}
