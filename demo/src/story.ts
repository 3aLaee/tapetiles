import type { Moment } from './data/source'
import type { Camera } from './view/camera'

export interface Stage {
  readonly camera: Camera
  /** Resolves when the final data for the current view is on screen. */
  settled(signal: AbortSignal): Promise<void>
  caption(moment: Moment | null): void
  /** Loads a view ahead of time, so the flight arrives at a sharp picture. */
  prepare(view: Moment['view']): void
  readonly reducedMotion: boolean
}

const OPENING_PAUSE = 900
const READING_TIME = 2_600

/**
 * Flies from the full history to a moment, then closer in until single trades show. Aborting
 * the signal ends it at once, wherever the view is.
 */
export async function playOpening(
  moment: Moment,
  stage: Stage,
  signal: AbortSignal,
): Promise<void> {
  const { camera } = stage
  if (stage.reducedMotion) {
    camera.jumpTo(moment.view)
    stage.caption(moment)
    return
  }
  signal.addEventListener('abort', () => camera.stop(), { once: true })
  await stage.settled(signal)
  stage.prepare(moment.view)
  await pause(OPENING_PAUSE, signal)
  if (signal.aborted || !(await camera.flyTo(moment.view))) return
  stage.caption(moment)
  if (!moment.closeup) return
  await stage.settled(signal)
  stage.prepare(moment.closeup)
  await pause(READING_TIME, signal)
  if (!signal.aborted) await camera.flyTo(moment.closeup)
}

function pause(duration: number, signal: AbortSignal): Promise<void> {
  if (signal.aborted) return Promise.resolve()
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, duration)
    signal.addEventListener(
      'abort',
      () => {
        clearTimeout(timer)
        resolve()
      },
      { once: true },
    )
  })
}
