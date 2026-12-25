import { createReadStream } from 'node:fs'
import { readdir, readFile, stat } from 'node:fs/promises'
import type { IncomingMessage, ServerResponse } from 'node:http'
import { join, relative, sep } from 'node:path'
import type { Plugin } from 'vite'

export interface DatasetOptions {
  /** Path under which the page finds the dataset, with slashes at both ends. */
  readonly base: string
  /** Folders to serve as one. Earlier ones win when both hold a file. */
  readonly folders: readonly string[]
}

const TYPES: Record<string, string> = {
  json: 'application/json',
  parquet: 'application/octet-stream',
}

/** File names of the layout. The pattern leaves no way to climb out of the folder. */
const SAFE_PATH = /^(?:[\w-]+\/)*[\w-]+\.(json|parquet)$/

/**
 * Serves a dataset that lives outside this package, with the Range requests the reader needs,
 * and copies it into the build. Vite can answer Range requests too, but not for two folders
 * joined into one, and the moments of the synthetic dataset live apart from its data.
 */
export function dataset({ base, folders }: DatasetOptions): Plugin {
  const handle = (
    request: IncomingMessage,
    response: ServerResponse,
    next: (error?: unknown) => void,
  ): void => {
    const path = (request.url ?? '').split('?')[0] ?? ''
    if (path.startsWith(base)) {
      serve(path.slice(base.length), folders, request, response).catch(next)
    } else {
      next()
    }
  }
  return {
    name: 'tapetiles-dataset',
    configureServer: (server) => {
      server.middlewares.use(handle)
    },
    async generateBundle() {
      const added = new Set<string>()
      for (const folder of folders) {
        for (const entry of await readdir(folder, { recursive: true, withFileTypes: true })) {
          const file = join(entry.parentPath, entry.name)
          const path = relative(folder, file).split(sep).join('/')
          if (!entry.isFile() || !SAFE_PATH.test(path) || added.has(path)) continue
          added.add(path)
          const fileName = `${base.slice(1)}${path}`
          this.emitFile({ type: 'asset', fileName, source: await readFile(file) })
        }
      }
    },
  }
}

async function serve(
  path: string,
  folders: readonly string[],
  request: IncomingMessage,
  response: ServerResponse,
): Promise<void> {
  const extension = SAFE_PATH.exec(path)?.[1]
  const file = extension && (await firstExisting(folders, path))
  if (!file) {
    response.writeHead(404).end()
    return
  }
  const headers = {
    'Content-Type': TYPES[extension] ?? 'application/octet-stream',
    'Accept-Ranges': 'bytes',
    'Cache-Control': 'no-cache',
  }
  const range = parseRange(request.headers.range, file.size)
  if (range === 'unsatisfiable') {
    response.writeHead(416, { 'Content-Range': `bytes */${file.size}` }).end()
    return
  }
  const { start, end } = range ?? { start: 0, end: file.size - 1 }
  response.writeHead(range ? 206 : 200, {
    ...headers,
    'Content-Length': end - start + 1,
    ...(range ? { 'Content-Range': `bytes ${start}-${end}/${file.size}` } : {}),
  })
  if (request.method === 'HEAD') {
    response.end()
    return
  }
  createReadStream(file.path, { start, end })
    .on('error', (error) => response.destroy(error))
    .pipe(response)
}

async function firstExisting(
  folders: readonly string[],
  path: string,
): Promise<{ path: string; size: number } | null> {
  for (const folder of folders) {
    const file = join(folder, path)
    const found = await stat(file).catch(() => null)
    if (found?.isFile()) return { path: file, size: found.size }
  }
  return null
}

/** Reads a single byte range. Anything else is ignored, which the standard allows. */
export function parseRange(
  header: string | undefined,
  size: number,
): { start: number; end: number } | 'unsatisfiable' | null {
  const match = /^bytes=(\d*)-(\d*)$/.exec(header ?? '')
  if (!match || (match[1] === '' && match[2] === '')) return null
  const last = match[2] === '' ? size - 1 : Number(match[2])
  const start = match[1] === '' ? Math.max(size - last, 0) : Number(match[1])
  const end = match[1] === '' ? size - 1 : Math.min(last, size - 1)
  return start > end || start >= size ? 'unsatisfiable' : { start, end }
}
