import { ManifestError } from './errors.js'
import { floorTo, MAX_TIME, parseTimeframe } from './time.js'
import type { Gap, MarketInfo } from './types.js'

export interface DataFile {
  path: string
  rows: number
  /** Lowest and highest `ts` in the file, in microseconds, both inclusive. */
  first: number
  last: number
  bytes: number
  footerBytes: number
}

export interface Level {
  name: string
  step: number
  files: DataFile[]
}

export interface Manifest {
  symbol: string
  base: string | null
  quote: string | null
  priceDecimals: number
  qtyDecimals: number
  first: number
  last: number
  trades: { rows: number; hasIds: boolean; files: DataFile[] }
  /** Finest first. */
  levels: Level[]
  bins: { step: number; binSize: number; files: DataFile[] } | null
  gaps: { from: number; to: number; kind: Gap['kind']; note: string | null }[]
  source: MarketInfo['source']
}

const FORMAT = 'tapetiles'
const VERSION = 1
const MAX_DECIMALS = 18
const BIN_STEP = 60e6
const MAGIC_BYTES = 4
/** `<partition>-<part>-<hash>.parquet`, which also rules out any way to leave the folder. */
const FILE_NAME = /^([0-9]{4}(-[0-9]{2})?|all)-[0-9]{3,}-[0-9a-f]{16}\.parquet$/

type Fields = Record<string, unknown>

/** Reads and checks a manifest. It may come from anywhere, so nothing in it is taken on trust. */
export function parseManifest(text: string): Manifest {
  let json: unknown
  try {
    json = JSON.parse(text)
  } catch (cause) {
    throw new ManifestError('The manifest is not valid JSON', { cause })
  }
  const root = asObject(json, 'The manifest')
  if (root.format !== FORMAT) {
    throw new ManifestError(`Not a TapeTiles manifest: format is ${JSON.stringify(root.format)}`)
  }
  if (root.version !== VERSION) {
    throw new ManifestError(
      `Layout version ${JSON.stringify(root.version)} is not supported. This reader needs version ${VERSION}`,
    )
  }

  const first = asInteger(root.first, 'first')
  const last = asInteger(root.last, 'last')
  const tradeFields = asObject(root.trades, 'trades')
  const trades = {
    ...readFiles(tradeFields, 'trades', 'trades', 0),
    hasIds: asBoolean(tradeFields.has_ids, 'trades.has_ids'),
  }
  check(trades.files[0]?.first === first, 'first does not match the first trade file')
  check(trades.files.at(-1)?.last === last, 'last does not match the last trade file')

  const symbol = asText(root.symbol, 'symbol')
  check(symbol !== '', 'symbol is empty')

  return {
    symbol,
    base: asOptionalText(root.base, 'base'),
    quote: asOptionalText(root.quote, 'quote'),
    priceDecimals: asInteger(root.price_decimals, 'price_decimals', 0, MAX_DECIMALS),
    qtyDecimals: asInteger(root.qty_decimals, 'qty_decimals', 0, MAX_DECIMALS),
    first,
    last,
    trades,
    levels: readLevels(root.levels, first, last),
    bins: readBins(root.bins, first, last),
    gaps: readGaps(root.gaps),
    source: readSource(root.source),
  }
}

function readLevels(value: unknown, first: number, last: number): Level[] {
  const entries = asArray(value, 'levels')
  check(entries.length > 0, 'levels is empty')
  let finer = 0
  return entries.map((entry, index) => {
    const fields = asObject(entry, `levels[${index}]`)
    const name = asText(fields.name, `levels[${index}].name`)
    const step = asInteger(fields.step, `level ${name}: step`, 1)
    check(parseTimeframe(name) === step, `level ${name} has step ${step}`)
    check(step > finer, `level ${name} is not coarser than the level before it`)
    finer = step
    const { files } = readFiles(fields, `level ${name}`, `bars/${name}`, 1)
    checkExtent(files, `level ${name}`, first, last, step)
    return { name, step, files }
  })
}

function readBins(value: unknown, first: number, last: number): Manifest['bins'] {
  if (value === null) return null
  const fields = asObject(value, 'bins')
  const step = asInteger(fields.step, 'bins.step')
  check(step === BIN_STEP, 'bins.step is not one minute')
  const { files } = readFiles(fields, 'bins', 'bins/1m', 0)
  checkExtent(files, 'bins', first, last, step)
  return { step, binSize: asInteger(fields.bin_size, 'bins.bin_size', 1), files }
}

/**
 * @param minGap lowest allowed difference between the end of a file and the start of the next.
 */
function readFiles(fields: Fields, what: string, folder: string, minGap: number) {
  const rows = asInteger(fields.rows, `${what}: rows`, 1)
  const entries = asArray(fields.files, `${what}: files`)
  check(entries.length > 0, `${what} has no files`)
  const paths = new Set<string>()
  let total = 0
  let previousEnd = Number.NEGATIVE_INFINITY
  const files = entries.map((entry, index) => {
    const file = readFile(entry, `${what}: files[${index}]`, folder)
    check(!paths.has(file.path), `${file.path} is listed twice`)
    check(file.first - previousEnd >= minGap, `${file.path} is not in time order`)
    paths.add(file.path)
    previousEnd = file.last
    total += file.rows
    return file
  })
  check(total === rows, `${what} lists ${rows} rows but its files hold ${total}`)
  return { rows, files }
}

function readFile(value: unknown, what: string, folder: string): DataFile {
  const fields = asObject(value, what)
  const path = asText(fields.path, `${what}.path`)
  const inFolder = path.startsWith(`${folder}/`)
  check(
    inFolder && FILE_NAME.test(path.slice(folder.length + 1)),
    `${what} has an unsafe or misplaced path ${JSON.stringify(path)}`,
  )
  const file = {
    path,
    rows: asInteger(fields.rows, `${path}: rows`, 1),
    first: asInteger(fields.first, `${path}: first`),
    last: asInteger(fields.last, `${path}: last`),
    bytes: asInteger(fields.bytes, `${path}: bytes`, 1),
    footerBytes: asInteger(fields.footer_bytes, `${path}: footer_bytes`, 1),
  }
  check(file.first <= file.last, `${path} ends before it starts`)
  check(file.footerBytes + MAGIC_BYTES < file.bytes, `${path} has an invalid footer size`)
  return file
}

/** Bars and bins are built from the trades, so they must start and end with them. */
function checkExtent(files: DataFile[], what: string, first: number, last: number, step: number) {
  const matches =
    files[0]?.first === floorTo(first, step) && files.at(-1)?.last === floorTo(last, step)
  check(matches, `${what} does not cover the same period as the trades`)
}

function readGaps(value: unknown): Manifest['gaps'] {
  let previousEnd = 0
  return asArray(value, 'gaps').map((entry, index) => {
    const gap = readGap(entry, index)
    check(gap.from >= previousEnd, `gaps[${index}] starts before the end of the gap before it`)
    previousEnd = gap.to
    return gap
  })
}

function readGap(value: unknown, index: number): Manifest['gaps'][number] {
  const fields = asObject(value, `gaps[${index}]`)
  const from = asInteger(fields.from, `gaps[${index}].from`)
  const to = asInteger(fields.to, `gaps[${index}].to`)
  const { kind } = fields
  check(from < to, `gaps[${index}] is empty or ends before it starts`)
  if (kind !== 'halt' && kind !== 'missing') {
    throw new ManifestError(`gaps[${index}].kind is neither "halt" nor "missing"`)
  }
  return { from, to, kind, note: asOptionalText(fields.note, `gaps[${index}].note`) }
}

function readSource(value: unknown): Manifest['source'] {
  const fields = asObject(value, 'source')
  return {
    name: asText(fields.name, 'source.name'),
    synthetic: asBoolean(fields.synthetic, 'source.synthetic'),
    url: asOptionalText(fields.url, 'source.url'),
    licence: asOptionalText(fields.licence, 'source.licence'),
    attribution: asOptionalText(fields.attribution, 'source.attribution'),
  }
}

function check(ok: boolean, message: string): void {
  if (!ok) throw new ManifestError(message)
}

function asObject(value: unknown, what: string): Fields {
  check(
    typeof value === 'object' && value !== null && !Array.isArray(value),
    `${what} is not an object`,
  )
  return value as Fields
}

function asArray(value: unknown, what: string): unknown[] {
  check(Array.isArray(value), `${what} is not a list`)
  return value as unknown[]
}

function asText(value: unknown, what: string): string {
  check(typeof value === 'string', `${what} is not a text`)
  return value as string
}

function asOptionalText(value: unknown, what: string): string | null {
  check(value === null || typeof value === 'string', `${what} is neither a text nor null`)
  return value as string | null
}

function asBoolean(value: unknown, what: string): boolean {
  check(typeof value === 'boolean', `${what} is neither true nor false`)
  return value as boolean
}

function asInteger(value: unknown, what: string, min = 0, max = MAX_TIME): number {
  check(
    Number.isSafeInteger(value) && (value as number) >= min && (value as number) <= max,
    `${what} is not a whole number from ${min} to ${max}`,
  )
  return value as number
}
