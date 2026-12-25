import { describe, expect, it } from 'vitest'
import { Camera } from '../src/view/camera'
import { coastDuration, coastOffset, easeShare, flight, releaseVelocity } from '../src/view/motion'
import { type Interval, limitsFor, spanOf } from '../src/view/transform'

const DAY = 86_400_000
const START = Date.UTC(2024, 0, 1)
const limits = limitsFor(START, START + 30 * DAY)
const FRAME = 1_000 / 60

/** Runs a camera until it stops, and fails instead of hanging when it never does. */
function run(camera: Camera, frame = FRAME): { views: Interval[]; elapsed: number } {
  const views: Interval[] = []
  let now = 1_000
  while (camera.tick(now)) {
    views.push(camera.view)
    now += frame
    if (now > 60_000) throw new Error('The camera never came to rest')
  }
  return { views, elapsed: now - 1_000 }
}

describe('inertia', () => {
  it('ends, and by then has less than half a pixel left to go', () => {
    for (const velocity of [0.02, -0.4, 3, 12]) {
      const duration = coastDuration(velocity)
      const total = coastOffset(velocity, 1e9)
      expect(duration).toBeGreaterThan(0)
      expect(duration).toBeLessThan(4_000)
      expect(Math.abs(total - coastOffset(velocity, duration))).toBeLessThanOrEqual(0.5 + 1e-9)
    }
  })

  it('does not start for a release that would not move half a pixel', () => {
    expect(coastDuration(0)).toBe(0)
    expect(coastDuration(0.001)).toBe(0)
  })

  it('starts at the speed of the pointer and only slows down', () => {
    expect(coastOffset(2, 0.001) / 0.001).toBeCloseTo(2, 3)
    const steps = [0, 100, 200, 300, 400].map((time) => coastOffset(2, time))
    const moved = steps.slice(1).map((offset, index) => offset - (steps[index] as number))
    expect(moved).toEqual([...moved].sort((a, b) => b - a))
  })

  it('takes the speed from the last moments before release', () => {
    const samples = [
      { time: 0, x: 0 },
      { time: 500, x: 900 },
      { time: 540, x: 920 },
      { time: 580, x: 940 },
    ]
    expect(releaseVelocity(samples, 580)).toBeCloseTo(0.5, 9)
  })

  it('carries even the wildest flick less than 1,500 pixels', () => {
    for (const x of [900, -900]) {
      const velocity = releaseVelocity(
        [
          { time: 0, x: 0 },
          { time: 10, x },
        ],
        10,
      )
      expect(Math.sign(velocity)).toBe(Math.sign(x))
      expect(Math.abs(coastOffset(velocity, 1e9))).toBeLessThan(1_500)
    }
  })

  it('gives no speed to a pointer that was held still, or to a single touch', () => {
    const samples = [
      { time: 0, x: 0 },
      { time: 40, x: 300 },
    ]
    expect(releaseVelocity(samples, 400)).toBe(0)
    expect(releaseVelocity([{ time: 0, x: 5 }], 1)).toBe(0)
    expect(releaseVelocity([], 1)).toBe(0)
  })
})

describe('easing', () => {
  it('covers the same distance at any frame rate', () => {
    const left = (frames: number): number =>
      Array.from({ length: frames }).reduce<number>(
        (rest) => rest * (1 - easeShare(200 / frames, 70)),
        1,
      )
    expect(left(12)).toBeCloseTo(left(3), 9)
  })
})

describe('flight', () => {
  const far = { from: START, to: START + 30 * DAY }
  const near = { from: START + 20 * DAY, to: START + 20 * DAY + 3_600_000 }

  it.each([
    ['into a detail', far, near],
    ['back out', near, far],
    ['sideways', near, { from: near.from - 9 * DAY, to: near.to - 9 * DAY }],
    ['without moving the centre', far, { from: START + 14 * DAY, to: START + 16 * DAY }],
  ])('starts and ends exactly right %s', (_, from, to) => {
    const path = flight(from, to)
    expect(path.length).toBeGreaterThan(0)
    expect(path.at(0)).toEqual(from)
    expect(path.at(1)).toEqual(to)
    // The formula has to meet both ends by itself, or the first and last frame would jump.
    for (const [share, end] of [
      [1e-6, from],
      [1 - 1e-6, to],
    ] as const) {
      const view = path.at(share)
      expect(Math.abs(view.from - end.from) / spanOf(end)).toBeLessThan(1e-3)
      expect(Math.abs(view.to - end.to) / spanOf(end)).toBeLessThan(1e-3)
    }
  })

  it('zooms out on the way when it travels far between two close views', () => {
    const to = { from: near.from - 9 * DAY, to: near.to - 9 * DAY }
    expect(spanOf(flight(near, to).at(0.5))).toBeGreaterThan(DAY)
  })

  it('has no length between equal views', () => {
    expect(flight(near, near).length).toBe(0)
  })
})

describe('camera', () => {
  const camera = (view: Interval, still = false): Camera =>
    new Camera(
      view,
      limits,
      () => {},
      () => still,
    )
  const middle = { from: START + 10 * DAY, to: START + 12 * DAY }

  it('comes to rest exactly on the target of a zoom', () => {
    const subject = camera(middle)
    subject.zoomBy(0.5, 0.25)
    const target = subject.destination
    const { elapsed } = run(subject)
    expect(subject.view).toEqual(target)
    expect(spanOf(subject.view)).toBeCloseTo(DAY, 1)
    expect(elapsed).toBeLessThan(1_000)
  })

  it('adds up wheel steps that arrive before the last one has finished', () => {
    const subject = camera(middle)
    subject.zoomBy(0.5, 0.5)
    subject.tick(0)
    subject.tick(FRAME)
    subject.zoomBy(0.5, 0.5)
    run(subject)
    expect(spanOf(subject.view)).toBeCloseTo(DAY / 2, 1)
  })

  it('stops coasting, both in open space and against the end of the data', () => {
    const open = camera(middle)
    open.coast(0.001, 1_000)
    run(open)
    expect(open.moving).toBe(false)
    expect(open.view.from).toBeGreaterThan(middle.from)

    const edge = camera({ from: START + 29 * DAY, to: START + 30 * DAY })
    edge.coast(0.05, 1_000)
    const { elapsed } = run(edge)
    expect(edge.view.to).toBeLessThanOrEqual(limits.full.to + DAY / 2)
    expect(elapsed).toBeLessThan(500)
  })

  it('coasts the same distance at 30 and at 120 frames a second', () => {
    const [slow, fast] = [camera(middle), camera(middle)]
    slow.coast(0.0008, 1_000)
    fast.coast(0.0008, 1_000)
    run(slow, 1_000 / 30)
    run(fast, 1_000 / 120)
    expect(Math.abs(slow.view.from - fast.view.from) / spanOf(middle)).toBeLessThan(0.001)
  })

  it('arrives at the end of a flight, and says so', async () => {
    const subject = camera(limits.full)
    const arrived = subject.flyTo(middle)
    run(subject)
    expect(await arrived).toBe(true)
    expect(subject.view.from).toBeCloseTo(middle.from, 1)
  })

  it('lets the visitor interrupt a flight at once', async () => {
    const subject = camera(limits.full)
    const arrived = subject.flyTo(middle)
    subject.tick(0)
    subject.tick(100)
    subject.stop()
    const { view } = subject
    expect(await arrived).toBe(false)
    expect(subject.tick(200)).toBe(false)
    expect(subject.view).toBe(view)
  })

  it('jumps instead of moving when reduced motion is preferred', async () => {
    const subject = camera(middle, true)
    subject.zoomBy(0.5, 0.5)
    expect(subject.moving).toBe(false)
    expect(spanOf(subject.view)).toBeCloseTo(DAY, 1)
    expect(await subject.flyTo(limits.full)).toBe(true)
    expect(subject.view).toBe(limits.full)
    subject.coast(1, 1_000)
    expect(subject.moving).toBe(false)
  })
})
