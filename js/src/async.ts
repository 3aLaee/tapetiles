/** Longest stretch of work before the page gets a chance to paint and handle input. */
const MAX_BLOCKING_MS = 8

let resumedAt = 0

/** Gives way to the page when the current stretch of work has run for long enough. */
export async function breathe(): Promise<void> {
  if (performance.now() - resumedAt < MAX_BLOCKING_MS) return
  // `setTimeout` would add up to 4 ms per turn in browsers.
  await new Promise<void>((resolve) => {
    const { port1, port2 } = new MessageChannel()
    port1.onmessage = () => {
      port1.close()
      resolve()
    }
    port2.postMessage(null)
  })
  resumedAt = performance.now()
}

/** Settles like `promise`, or rejects with the signal's reason as soon as it aborts. */
export async function abortable<T>(promise: Promise<T>, signal?: AbortSignal): Promise<T> {
  if (!signal) return promise
  let stop = () => {}
  const aborted = new Promise<never>((_, reject) => {
    stop = () => reject(signal.reason)
  })
  signal.addEventListener('abort', stop)
  if (signal.aborted) stop()
  try {
    return await Promise.race([aborted, promise])
  } finally {
    signal.removeEventListener('abort', stop)
  }
}

/**
 * Runs a task that has to call `alive` again and again. When it stays silent for `ms`, its own
 * signal aborts with `reason` and the result is a rejection, even if the task ignores the signal.
 */
export async function supervise<T>(
  task: (signal: AbortSignal, alive: () => void) => Promise<T>,
  signal: AbortSignal,
  ms: number,
  reason: unknown,
): Promise<T> {
  const controller = new AbortController()
  const stop = () => controller.abort(signal.reason)
  let timer: ReturnType<typeof setTimeout> | undefined
  const alive = () => {
    clearTimeout(timer)
    if (controller.signal.aborted) return
    timer = setTimeout(() => controller.abort(reason), ms)
  }
  signal.addEventListener('abort', stop)
  if (signal.aborted) stop()
  alive()
  try {
    return await abortable(task(controller.signal, alive), controller.signal)
  } finally {
    clearTimeout(timer)
    signal.removeEventListener('abort', stop)
  }
}

export function sleep(ms: number, signal: AbortSignal): Promise<void> {
  let timer: ReturnType<typeof setTimeout>
  const elapsed = new Promise<void>((resolve) => {
    timer = setTimeout(resolve, ms)
  })
  return abortable(elapsed, signal).finally(() => clearTimeout(timer))
}
