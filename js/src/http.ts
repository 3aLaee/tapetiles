import { sleep, supervise } from './async.js'
import { RequestError } from './errors.js'
import type { DataFile } from './manifest.js'
import { floorTo } from './time.js'
import type { FetchEvent, OpenOptions, Stats } from './types.js'

/** Bytes of a file, starting at `offset`. They can be more than was asked for. */
export interface Received {
  offset: number
  bytes: Uint8Array
}

const MAX_MANIFEST_BYTES = 32 * 2 ** 20
/** Largest file to accept whole from a server that ignores the Range header. */
const MAX_UNWANTED_BYTES = 2 ** 20
/**
 * Chromium caches a range only in whole blocks of this size, counted from the start of the file.
 * A repeated range that cuts through a block would need the network again for each cut.
 */
const CACHE_BLOCK_BYTES = 1024
const MAX_ATTEMPTS = 3
const FIRST_RETRY_MS = 250
const MAX_RETRY_MS = 5_000
/** Longest wait for the next bytes. A silent server would keep its place in the queue for ever. */
const MAX_SILENCE_MS = 20_000

/** A failure that may go away, such as a dropped connection or a busy server. */
class TemporaryFailure {
  constructor(
    readonly error: RequestError,
    readonly waitMs = 0,
  ) {}
}

/** A response whose body is still to be read. */
interface Answer {
  response: Response
  url: string
  /** Tells that bytes have arrived, so that the wait for the next ones starts again. */
  alive: () => void
}

/** Fetches parts of the dataset, checks that they are what was asked for, and counts them. */
export class Http {
  constructor(
    private readonly manifestUrl: URL,
    private readonly options: OpenOptions,
    private readonly stats: Stats,
    private readonly maxSilenceMs = MAX_SILENCE_MS,
  ) {}

  async manifest(signal: AbortSignal): Promise<string> {
    const url = this.manifestUrl.href
    const { value: bytes } = await this.attempt(url, {}, signal, async (answer) => {
      if (answer.response.status !== 200) throw await unexpected(answer)
      return this.readUpTo(answer, MAX_MANIFEST_BYTES)
    })
    this.stats.requests++
    return new TextDecoder().decode(bytes)
  }

  /** Fetches at least the bytes from `from` up to but not including `to`. */
  async file(file: DataFile, from: number, to: number, signal: AbortSignal): Promise<Received> {
    const url = new URL(file.path, this.manifestUrl).href
    const start = floorTo(from, CACHE_BLOCK_BYTES)
    const end = Math.min(floorTo(to - 1, CACHE_BLOCK_BYTES) + CACHE_BLOCK_BYTES, file.bytes)
    const whole = start === 0 && end === file.bytes
    // A plain request for a whole file can use the browser's cache and needs no CORS preflight.
    const headers = whole ? {} : { Range: `bytes=${start}-${end - 1}` }

    const { value, duration } = await this.attempt(url, headers, signal, async (answer) => {
      const { response } = answer
      if (response.status === 206 && !whole) {
        checkContentRange(answer, file, start, end)
        return { offset: start, bytes: await this.readExactly(answer, end - start) }
      }
      if (response.status !== 200) throw await unexpected(answer)
      if (!whole && file.bytes > MAX_UNWANTED_BYTES) {
        await discard(response)
        throw new RequestError(
          `The server ignored the Range header and offered the whole file of ${file.bytes} bytes. The host must support Range requests`,
          url,
          response.status,
        )
      }
      return { offset: 0, bytes: await this.readExactly(answer, file.bytes) }
    })

    const { offset, bytes } = value
    this.stats.requests++
    this.report({
      path: file.path,
      start: offset,
      end: offset + bytes.length,
      size: file.bytes,
      duration,
    })
    return value
  }

  /** A mistake in the page's callback is an uncaught error of the page, not a failed download. */
  private report(event: FetchEvent): void {
    try {
      this.options.onFetch?.(event)
    } catch (error) {
      queueMicrotask(() => {
        throw error
      })
    }
  }

  /** Sends a request, and repeats it after a failure that may go away. */
  private async attempt<T>(
    url: string,
    headers: Record<string, string>,
    signal: AbortSignal,
    read: (answer: Answer) => Promise<T>,
  ): Promise<{ value: T; duration: number }> {
    const fetch = this.options.fetch ?? globalThis.fetch
    const silence = `No data arrived for ${this.maxSilenceMs / 1000} seconds`
    const silent = new TemporaryFailure(new RequestError(silence, url, null))
    const send = async (ownSignal: AbortSignal, alive: () => void) => {
      const init = { headers: { ...this.options.headers, ...headers }, signal: ownSignal }
      const response = await fetch(url, init).catch((cause) => {
        throw networkFailure(url, cause)
      })
      alive()
      return read({ response, url, alive })
    }
    for (let attempt = 1; ; attempt++) {
      const began = performance.now()
      try {
        const value = await supervise(send, signal, this.maxSilenceMs, silent)
        return { value, duration: performance.now() - began }
      } catch (failure) {
        signal.throwIfAborted()
        if (!(failure instanceof TemporaryFailure)) throw failure
        if (attempt === MAX_ATTEMPTS) throw failure.error
        const backoff = FIRST_RETRY_MS * 2 ** (attempt - 1)
        await sleep(Math.min(Math.max(backoff, failure.waitMs), MAX_RETRY_MS), signal)
      }
    }
  }

  private async readExactly(answer: Answer, length: number): Promise<Uint8Array> {
    const bytes = await this.readUpTo(answer, length)
    if (bytes.length === length) return bytes
    throw new RequestError(
      `The response stopped after ${bytes.length} of ${length} bytes`,
      answer.url,
      answer.response.status,
    )
  }

  /** Reads the body piece by piece, so that a wrong answer cannot fill the memory. */
  private async readUpTo({ response, url, alive }: Answer, limit: number): Promise<Uint8Array> {
    const pieces: Uint8Array[] = []
    let length = 0
    const reader = response.body?.getReader()
    while (reader) {
      const { value, done } = await reader.read().catch((cause) => {
        throw networkFailure(url, cause)
      })
      if (done) break
      alive()
      this.stats.bytes += value.length
      length += value.length
      pieces.push(value)
      if (length > limit) {
        await reader.cancel()
        throw new RequestError(
          `The response is longer than the expected ${limit} bytes`,
          url,
          response.status,
        )
      }
    }
    return join(pieces, length)
  }
}

function networkFailure(url: string, cause: unknown): TemporaryFailure {
  const message = 'The request failed. The host may be down, or may not allow this page (CORS)'
  return new TemporaryFailure(new RequestError(message, url, null, { cause }))
}

async function unexpected({ response, url }: Answer): Promise<unknown> {
  await discard(response)
  const { status } = response
  const error = new RequestError(`The server answered with status ${status}`, url, status)
  if (status !== 429 && status < 500) return error
  const seconds = Number(response.headers.get('Retry-After'))
  return new TemporaryFailure(error, Number.isFinite(seconds) ? seconds * 1000 : 0)
}

/** Frees the connection. The body is not wanted, so an error while closing it is no loss. */
async function discard(response: Response): Promise<void> {
  await response.body?.cancel().catch(() => {})
}

function checkContentRange(
  { response, url }: Answer,
  file: DataFile,
  start: number,
  end: number,
): void {
  const header = response.headers.get('Content-Range')
  // Browsers hide this header unless the host exposes it, so it may be missing.
  if (header === null) return
  const match = /^bytes (\d+)-(\d+)\/(\d+|\*)$/.exec(header.trim())
  const right =
    match &&
    Number(match[1]) === start &&
    Number(match[2]) === end - 1 &&
    (match[3] === '*' || Number(match[3]) === file.bytes)
  if (right) return
  throw new RequestError(
    `Asked for bytes ${start}-${end - 1}/${file.bytes} but the server sent "${header}"`,
    url,
    response.status,
  )
}

function join(pieces: Uint8Array[], length: number): Uint8Array {
  const [only] = pieces
  if (only && pieces.length === 1) return only
  const bytes = new Uint8Array(length)
  let offset = 0
  for (const piece of pieces) {
    bytes.set(piece, offset)
    offset += piece.length
  }
  return bytes
}
