// Measures how long a visitor waits while zooming through a dataset, on imitated networks.
//
//   npm run build -w js
//   cargo run --release -p tapetiles-bench -- --out <folder>
//   node bench/measure.mjs <folder>
//
// The network is a replacement `fetch` that waits one round trip per request and shares one
// link between all requests. It leaves out TLS and TCP slow start, so a first visit to a real
// site is slower than shown here.

import { open as openFile, readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { open } from '../js/dist/index.js'

const NETWORKS = [
  { name: '10 Mbps, 80 ms', mbps: 10, delay: 80 },
  { name: '20 Mbps, 60 ms', mbps: 20, delay: 60 },
  { name: '100 Mbps, 20 ms', mbps: 100, delay: 20 },
]
const SESSIONS = 12
const WIDTH = 1200
const ZOOM = 0.35
const NARROWEST = 60_000
const BASE = 'https://bench.invalid/'

const folder = process.argv[2]
if (!folder) {
  console.error('usage: node bench/measure.mjs <dataset folder>')
  process.exit(2)
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

function imitate({ mbps, delay }) {
  const bytesPerMs = (mbps * 1e6) / 8 / 1000
  let linkFree = 0
  return async (url, { headers, signal } = {}) => {
    const path = join(folder, String(url).slice(BASE.length))
    const range = /^bytes=(\d+)-(\d+)$/.exec(new Headers(headers).get('range') ?? '')
    const asked = performance.now()
    const { body, total, start } = range
      ? await readRange(path, Number(range[1]), Number(range[2]))
      : await readFile(path).then((body) => ({ body, total: body.length, start: 0 }))
    linkFree = Math.max(linkFree, asked + delay) + body.length / bytesPerMs
    await sleep(linkFree - performance.now())
    signal?.throwIfAborted()
    const end = start + body.length - 1
    return new Response(body, {
      status: range ? 206 : 200,
      headers: {
        'content-length': String(body.length),
        ...(range && { 'content-range': `bytes ${start}-${end}/${total}` }),
      },
    })
  }
}

async function readRange(path, start, last) {
  const file = await openFile(path)
  try {
    const { size } = await file.stat()
    const body = Buffer.alloc(Math.min(last, size - 1) - start + 1)
    await file.read(body, 0, body.length, start)
    return { body, total: size, start }
  } finally {
    await file.close()
  }
}

/** Repeats the same visits on every network. */
function randomFrom(seed) {
  let state = seed
  return () => {
    state = (Math.imul(state, 1_103_515_245) + 12_345) >>> 0
    return state / 2 ** 32
  }
}

async function visit(network, random) {
  const events = []
  const market = await timed(() =>
    open(`${BASE}manifest.json`, {
      fetch: imitate(network),
      onFetch: (event) => events.push(event),
    }),
  )
  const { info, stats } = market.value
  const views = []
  let span = info.end - info.first
  const target = info.first + random() * span
  let from = info.first
  while (true) {
    const before = { ...stats }
    events.length = 0
    const request = { from, to: from + span, width: WIDTH }
    const { value, ms } = await timed(() => market.value.view(request))
    const again = await timed(() => market.value.view(request))
    // Footers and whole small files end where the file ends. Row groups never do.
    const rows = events.filter((event) => event.end < event.size)
    views.push({
      ms,
      cachedMs: again.ms,
      requests: stats.requests - before.requests,
      bytes: stats.bytes - before.bytes,
      rowBytes: rows.reduce((sum, { start, end }) => sum + end - start, 0),
      items: value.time.length,
    })
    if (span <= NARROWEST) break
    span = Math.max(span * ZOOM, NARROWEST)
    from = Math.min(Math.max(target - span / 2, info.first), info.end - span)
  }
  market.value.close()
  return { first: market.ms + views[0].ms, views }
}

async function timed(run) {
  const start = performance.now()
  const value = await run()
  return { value, ms: performance.now() - start }
}

function quantile(values, q) {
  const sorted = values.toSorted((a, b) => a - b)
  return sorted[Math.min(Math.ceil(q * sorted.length) - 1, sorted.length - 1)]
}

const manifest = JSON.parse(await readFile(join(folder, 'manifest.json'), 'utf8'))
const size = (files) => files.reduce((sum, { bytes }) => sum + bytes, 0)
const trades = size(manifest.trades.files)
const levels = manifest.levels.map(({ name, files }) => [name, size(files)])
const bars = levels.reduce((sum, [, bytes]) => sum + bytes, 0)
const mb = (bytes) => `${(bytes / 1e6).toFixed(1)} MB`
const share = (bytes) => `${((100 * bytes) / trades).toFixed(1)}%`
console.log(`${manifest.trades.rows.toLocaleString('en')} trades, ${mb(trades)}`)
console.log(`${(trades / manifest.trades.rows).toFixed(2)} bytes per trade`)
console.log(`bars add ${share(bars)}: ${levels.map(([n, b]) => `${n} ${share(b)}`).join(', ')}`)
if (manifest.bins) console.log(`bins add ${share(size(manifest.bins.files))}`)

for (const network of NETWORKS) {
  const random = randomFrom(7)
  const visits = []
  for (let n = 0; n < SESSIONS; n++) visits.push(await visit(network, random))
  const views = visits.flatMap(({ views }) => views)
  const fresh = visits.flatMap(({ views }) => views.slice(1)).filter(({ requests }) => requests > 0)
  const of = (list, key, q) =>
    Math.round(
      quantile(
        list.map((view) => view[key]),
        q,
      ),
    )
  // The same rows without footers, in one round trip, is the best any other file format could
  // do unless it also compresses better.
  const bytesPerMs = (network.mbps * 1e6) / 8 / 1000
  const ideal = fresh.map(({ rowBytes }) => network.delay + rowBytes / bytesPerMs)
  console.log(
    `\n${network.name}: ${views.length} views, ${fresh.length} new zooms that needed the network`,
  )
  console.log(
    `  first view   p50 ${Math.round(
      quantile(
        visits.map((v) => v.first),
        0.5,
      ),
    )} ms, slowest ${Math.round(
      quantile(
        visits.map((v) => v.first),
        1,
      ),
    )} ms`,
  )
  console.log(`  new zoom     p50 ${of(fresh, 'ms', 0.5)} ms, p95 ${of(fresh, 'ms', 0.95)} ms`)
  console.log(
    `  cached zoom  p50 ${of(views, 'cachedMs', 0.5)} ms, p95 ${of(views, 'cachedMs', 0.95)} ms`,
  )
  console.log(
    `  requests     p50 ${of(fresh, 'requests', 0.5)}, p95 ${of(fresh, 'requests', 0.95)}`,
  )
  console.log(
    `  kilobytes    p50 ${Math.round(of(fresh, 'bytes', 0.5) / 1000)}, p95 ${Math.round(of(fresh, 'bytes', 0.95) / 1000)}`,
  )
  console.log(
    `  ideal format p50 ${Math.round(quantile(ideal, 0.5))} ms, p95 ${Math.round(quantile(ideal, 0.95))} ms`,
  )
}
