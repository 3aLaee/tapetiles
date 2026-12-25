import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Moment } from '../src/data/source'
import { playOpening, type Stage } from '../src/story'
import { Camera } from '../src/view/camera'
import { limitsFor } from '../src/view/transform'

const DAY = 86_400_000
const START = Date.UTC(2024, 0, 1)
const limits = limitsFor(START, START + 30 * DAY)
const moment: Moment = {
  title: 'Crash',
  note: 'The price falls.',
  view: { from: START + 17 * DAY, to: START + 22 * DAY },
  closeup: { from: START + 19 * DAY, to: START + 19 * DAY + 14_400_000 },
}

describe('the opening', () => {
  let camera: Camera
  let captions: (Moment | null)[]
  let stage: Stage
  let frames: ReturnType<typeof setInterval>

  beforeEach(() => {
    vi.useFakeTimers({ now: 5_000 })
    camera = new Camera(
      limits.full,
      limits,
      () => {},
      () => false,
    )
    frames = setInterval(() => camera.tick(Date.now()), 16)
    captions = []
    stage = {
      camera,
      settled: () => Promise.resolve(),
      caption: (shown) => captions.push(shown),
      prepare: () => {},
      reducedMotion: false,
    }
  })
  afterEach(() => {
    clearInterval(frames)
    vi.useRealTimers()
  })

  it('flies from the full history to the moment, and then closer', async () => {
    const story = playOpening(moment, stage, new AbortController().signal)
    expect(camera.view).toBe(limits.full)
    await vi.advanceTimersByTimeAsync(20_000)
    await story
    expect(camera.view.from).toBeCloseTo(moment.closeup?.from ?? 0, 1)
    expect(captions).toEqual([moment])
  })

  it.each([100, 1_500, 5_500, 9_000])(
    'stops at once when it is interrupted after %i ms',
    async (time) => {
      const visitor = new AbortController()
      const story = playOpening(moment, stage, visitor.signal)
      await vi.advanceTimersByTimeAsync(time)
      visitor.abort()
      const { view } = camera
      await vi.advanceTimersByTimeAsync(20_000)
      await story
      expect(camera.view).toBe(view)
    },
  )

  it('goes straight to the moment for visitors who prefer less motion', async () => {
    await playOpening(moment, { ...stage, reducedMotion: true }, new AbortController().signal)
    expect(camera.view.from).toBeCloseTo(moment.view.from, 1)
    expect(camera.moving).toBe(false)
    expect(captions).toEqual([moment])
  })
})
