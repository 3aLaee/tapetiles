import { readFileSync } from 'node:fs'
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'
import type { AddressInfo } from 'node:net'
import { fileURLToPath, pathToFileURL } from 'node:url'

/** The end-to-end test points this at a copy of the fixture written by the Rust packer. */
const { TAPETILES_DATASET } = process.env
const FIXTURE = TAPETILES_DATASET
  ? pathToFileURL(`${TAPETILES_DATASET}/`)
  : new URL('../../../spec/fixtures/synthetic/', import.meta.url)

export interface Hit {
  path: string
  /** Half-open byte range, or null for a request without a Range header. */
  range: [start: number, end: number] | null
  headers: IncomingMessage['headers']
  /** Whether the client went away before the answer was complete. */
  aborted: boolean
}

export interface Exchange {
  hit: Hit
  request: IncomingMessage
  response: ServerResponse
  body: Buffer
}

export function readFixture(path: string): Buffer {
  return readFileSync(fileURLToPath(new URL(path, FIXTURE)))
}

// biome-ignore lint/suspicious/noExplicitAny: tests change the manifest freely.
export function fixtureManifest(): any {
  return JSON.parse(readFixture('manifest.json').toString())
}

/** A static file host over real HTTP, which can be told to misbehave. */
export class FixtureServer {
  hits: Hit[] = []
  running = 0
  mostRunning = 0
  /** Files served instead of the ones on disk. */
  readonly files = new Map<string, Buffer>()
  /** Runs before the normal answer. Returning true means that the request has been dealt with. */
  intercept: (exchange: Exchange) => boolean | Promise<boolean> = () => false

  private constructor(private readonly server: Server) {
    server.on('request', (request, response) => void this.answer(request, response))
  }

  static async start(): Promise<FixtureServer> {
    const server = createServer()
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
    return new FixtureServer(server)
  }

  get url(): string {
    return `http://127.0.0.1:${(this.server.address() as AddressInfo).port}/data/manifest.json`
  }

  /** Requests for data files, without the manifest. */
  get dataHits(): Hit[] {
    return this.hits.filter(({ path }) => path !== 'manifest.json')
  }

  reset(): void {
    this.hits = []
    this.mostRunning = 0
    this.files.clear()
    this.intercept = () => false
  }

  setManifest(manifest: unknown): void {
    this.files.set('manifest.json', Buffer.from(JSON.stringify(manifest)))
  }

  async stop(): Promise<void> {
    this.server.closeAllConnections()
    await new Promise((resolve) => this.server.close(resolve))
  }

  private async answer(request: IncomingMessage, response: ServerResponse): Promise<void> {
    const path = (request.url ?? '').replace('/data/', '')
    const match = /^bytes=(\d+)-(\d+)$/.exec(request.headers.range ?? '')
    const range: Hit['range'] = match ? [Number(match[1]), Number(match[2]) + 1] : null
    const hit = { path, range, headers: request.headers, aborted: false }
    this.hits.push(hit)
    this.running++
    this.mostRunning = Math.max(this.mostRunning, this.running)
    response.on('close', () => {
      this.running--
      hit.aborted = !response.writableFinished
    })

    let body: Buffer
    try {
      body = this.files.get(path) ?? readFixture(path)
    } catch {
      response.writeHead(404).end()
      return
    }
    if (await this.intercept({ hit, request, response, body })) return
    if (!range) {
      response.writeHead(200, { 'Content-Length': body.length }).end(body)
      return
    }
    const [start, end] = range
    const part = body.subarray(start, end)
    response
      .writeHead(206, {
        'Content-Length': part.length,
        'Content-Range': `bytes ${start}-${end - 1}/${body.length}`,
      })
      .end(part)
  }
}
