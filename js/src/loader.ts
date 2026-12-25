import { abortable, breathe } from './async.js'
import type { Cache } from './cache.js'
import { ClosedError } from './errors.js'
import type { Http } from './http.js'
import type { DataFile } from './manifest.js'
import { RequestQueue, type Ticket } from './queue.js'

/** Unwanted bytes worth fetching to save a request. About 25 ms at 20 Mbps. */
const MAX_GAP_BYTES = 64 * 1024
/** Splits long reads, so that they run in parallel and a retry repeats less. */
const MAX_REQUEST_BYTES = 2 * 2 ** 20

/** A piece of a file that is downloaded, decoded and cached as one unit. */
export interface Resource<T> {
  /** Unique for this file and piece. */
  key: string
  file: DataFile
  start: number
  end: number
  /** The bytes, when an earlier request already brought them along. */
  local?: Uint8Array | undefined
  /** `whole` is the complete file, when the server sent it. */
  decode(bytes: Uint8Array, whole: Uint8Array | null): Decoded<T>
}

export interface Decoded<T> {
  value: T
  /** Memory to count against the cache limit. */
  bytes: number
}

/** Values that stay in the cache until they are released. */
export interface Lease<T> {
  values: T[]
  release(): void
}

/** How one public call loads its data. */
export interface LoadContext {
  signal: AbortSignal | undefined
  background: boolean
  /** Set once the call had to wait for the network. */
  usedNetwork: boolean
}

/** One request that is running or waiting, with everyone who needs its result. */
interface Download {
  resources: Resource<unknown>[]
  results: Map<string, unknown>
  done: Promise<void>
  abort: AbortController
  ticket: Ticket
  users: number
}

/** Answers from the cache, joins downloads that are already running, and starts the rest. */
export class Loader {
  private readonly queue = new RequestQueue()
  /** Unfinished downloads by the key of each resource they bring. */
  private readonly pending = new Map<string, Download>()
  private closed = false

  constructor(
    private readonly http: Http,
    private readonly cache: Cache,
  ) {}

  /** Returns a value without touching the network, or undefined. */
  cached<T>(resource: Resource<T>): T | undefined {
    const value = this.cache.get<T>(resource.key)
    if (value !== undefined || !resource.local || this.closed) return value
    const decoded = this.store(resource, resource.local, null)
    this.cache.unpin(resource.key)
    return decoded
  }

  /** Loads resources that are in file order. The caller must release the lease. */
  async load<T>(resources: Resource<T>[], context: LoadContext): Promise<Lease<T>> {
    this.assertOpen()
    context.signal?.throwIfAborted()

    const pinned: string[] = []
    const joined = new Set<Download>()
    const release = () => {
      for (const key of pinned.splice(0)) this.cache.unpin(key)
      for (const download of joined) this.leave(download)
      joined.clear()
    }
    const found = new Map<string, T>()
    const local: Resource<T>[] = []
    const missing: Resource<T>[] = []
    for (const resource of resources) {
      const value = this.cache.pin<T>(resource.key)
      const download = this.pending.get(resource.key)
      if (value !== undefined) {
        pinned.push(resource.key)
        found.set(resource.key, value)
      } else if (resource.local) local.push(resource)
      else if (download) joined.add(download)
      else missing.push(resource)
    }
    for (const run of mergeRanges(missing)) joined.add(this.start(run, context.background))
    for (const download of joined) {
      download.users++
      if (!context.background) this.queue.promote(download.ticket)
    }

    try {
      for (const resource of local) {
        await this.pause(context.signal)
        found.set(resource.key, this.store(resource, resource.local as Uint8Array, null))
        pinned.push(resource.key)
      }
      if (joined.size > 0) {
        context.usedNetwork = true
        await abortable(Promise.all([...joined].map(({ done }) => done)), context.signal)
      }
      const values = resources.map(({ key }) => {
        if (found.has(key)) return found.get(key) as T
        const download = [...joined].find(({ results }) => results.has(key))
        return download?.results.get(key) as T
      })
      return { values, release }
    } catch (error) {
      release()
      throw error
    }
  }

  /** Lets the page breathe between two pieces of work, then checks that the work still matters. */
  async pause(signal: AbortSignal | undefined): Promise<void> {
    await breathe()
    this.assertOpen()
    signal?.throwIfAborted()
  }

  assertOpen(): void {
    if (this.closed) throw new ClosedError()
  }

  close(): void {
    this.closed = true
    for (const { abort } of this.pending.values()) abort.abort(new ClosedError())
    this.pending.clear()
    this.cache.clear()
  }

  private start(resources: Resource<unknown>[], background: boolean): Download {
    const download: Download = {
      resources,
      results: new Map(),
      done: Promise.resolve(),
      abort: new AbortController(),
      ticket: { background },
      users: 0,
    }
    for (const { key } of resources) this.pending.set(key, download)
    download.done = this.run(download).finally(() => this.forget(download))
    // Everyone who needs the result also waits for it. When they have all left, nobody does.
    download.done.catch(() => {})
    return download
  }

  private async run({ resources, results, abort, ticket }: Download): Promise<void> {
    const { signal } = abort
    const { file, start } = resources[0] as Resource<unknown>
    const { end } = resources.at(-1) as Resource<unknown>
    const { offset, bytes } = await this.queue.run(ticket, signal, () =>
      this.http.file(file, start, end, signal),
    )
    const whole = bytes.length === file.bytes ? bytes : null
    for (const resource of resources) {
      await breathe()
      signal.throwIfAborted()
      const part = bytes.subarray(resource.start - offset, resource.end - offset)
      results.set(resource.key, this.store(resource, part, whole))
    }
  }

  /** Decodes a resource into the cache, where it stays pinned for the caller. */
  private store<T>(resource: Resource<T>, part: Uint8Array, whole: Uint8Array | null): T {
    const { value, bytes } = resource.decode(part, whole)
    this.cache.add(resource.key, value, bytes)
    return value
  }

  /** The last one to leave cancels the request, or lets go of what it brought. */
  private leave(download: Download): void {
    if (--download.users > 0) return
    download.abort.abort()
    this.forget(download)
    for (const key of download.results.keys()) this.cache.unpin(key)
    download.results.clear()
  }

  private forget(download: Download): void {
    for (const { key } of download.resources) {
      if (this.pending.get(key) === download) this.pending.delete(key)
    }
  }
}

/** Groups resources, which must be in file order, so that neighbours share one request. */
function mergeRanges<T>(resources: Resource<T>[]): Resource<T>[][] {
  const runs: Resource<T>[][] = []
  let current: Resource<T>[] = []
  let start = 0
  let end = 0
  for (const resource of resources) {
    const fits =
      current[0]?.file === resource.file &&
      resource.start - end <= MAX_GAP_BYTES &&
      resource.end - start <= MAX_REQUEST_BYTES
    if (fits) {
      current.push(resource)
      end = resource.end
    } else {
      current = [resource]
      runs.push(current)
      start = resource.start
      end = resource.end
    }
  }
  return runs
}
