import { BarBuilder, FootprintBuilder, type Scales, TradeBuilder } from './builders.js'
import { Cache } from './cache.js'
import { CorruptFileError, TapeTilesError, TooManyTradesError } from './errors.js'
import { Http } from './http.js'
import { Scale } from './integers.js'
import { pickLevel } from './levels.js'
import { type LoadContext, Loader } from './loader.js'
import { type Level, type Manifest, parseManifest } from './manifest.js'
import { countEnclosed, countRows, overlapping, type Piece, Reader } from './reader.js'
import {
  type BarRows,
  type BinRows,
  barTable,
  binTable,
  notionalTable,
  type Table,
  type TradeRows,
  tradeTable,
} from './tables.js'
import { alignRange, type Range, toMillis, toRange, toTimeframe } from './time.js'
import type {
  Bars,
  BarsRequest,
  Footprint,
  FootprintRequest,
  Market,
  MarketInfo,
  OpenOptions,
  Stats,
  Trades,
  TradesRequest,
  ViewRequest,
} from './types.js'

const DEFAULT_CACHE_BYTES = 64 * 2 ** 20
const DEFAULT_VIEW_TRADES = 10_000
const DEFAULT_TRADE_LIMIT = 50_000
const MAX_BARS_PER_PIXEL = 2

interface StoredLevel {
  name: string
  step: number
  bars: Table<BarRows>
  notional: Table<Uint32Array>
}

/** A checked `ViewRequest`. */
interface View {
  range: Range
  width: number
  maxTrades: number
}

/** Opens a dataset by the address of its `manifest.json`. */
export async function open(url: string | URL, options: OpenOptions = {}): Promise<Market> {
  const cacheBytes = options.cacheBytes ?? DEFAULT_CACHE_BYTES
  if (!(cacheBytes >= 0)) throw new RangeError('cacheBytes must be zero or more')
  const signal = options.signal ?? new AbortController().signal
  signal.throwIfAborted()

  const stats: Stats = { requests: 0, bytes: 0, cacheHits: 0 }
  const http = new Http(resolveUrl(url), options, stats)
  const manifest = parseManifest(await http.manifest(signal))
  return new StaticMarket(manifest, new Loader(http, new Cache(cacheBytes)), stats)
}

class StaticMarket implements Market {
  readonly info: MarketInfo
  private readonly reader: Reader
  private readonly scales: Scales
  private readonly trade: Table<TradeRows>
  private readonly bin: Table<BinRows> | null
  /** Finest first. */
  private readonly levels: StoredLevel[]

  constructor(
    manifest: Manifest,
    private readonly loader: Loader,
    readonly stats: Stats,
  ) {
    const { priceDecimals, qtyDecimals, bins } = manifest
    this.reader = new Reader(loader)
    this.scales = {
      price: new Scale(priceDecimals),
      qty: new Scale(qtyDecimals),
      notional: new Scale(priceDecimals + qtyDecimals),
    }
    this.trade = tradeTable(manifest)
    this.bin = bins && binTable(manifest, bins)
    this.levels = manifest.levels.map((level: Level) => ({
      name: level.name,
      step: level.step,
      bars: barTable(manifest, level),
      notional: notionalTable(manifest, level),
    }))
    this.info = describe(manifest, this.scales.price)
  }

  view(request: ViewRequest): Promise<Bars | Trades> {
    return this.answer(request.signal, (context) => this.loadView(toView(request), context))
  }

  peek(request: Omit<ViewRequest, 'signal'>): Bars | Trades | null {
    const view = toView(request)
    try {
      return this.peekTrades(view) ?? this.peekBars(view)
    } catch (error) {
      // `view` meets the same file and reports it. Until then there is just nothing to draw.
      if (error instanceof CorruptFileError) return null
      throw error
    }
  }

  async prefetch(request: ViewRequest): Promise<void> {
    try {
      const { range, ...rest } = toView(request)
      const loads = neighbours(range).map((neighbour) =>
        this.loadView(
          { range: neighbour, ...rest },
          { signal: request.signal, background: true, usedNetwork: false },
        ),
      )
      await Promise.allSettled(loads)
    } catch {
      // Part of the contract: a prefetch is only a hint, and `view` reports any real problem.
    }
  }

  bars(request: BarsRequest): Promise<Bars> {
    return this.answer(request.signal, (context) => {
      const step = toTimeframe(request.timeframe)
      const range = alignRange(toRange(request), step)
      const level = this.levels.findLast((stored) => step % stored.step === 0)
      const { timeframe, notional = false } = request
      return level
        ? this.loadBars(level, timeframe, step, range, notional, context)
        : this.buildBars(timeframe, step, range, notional, context)
    })
  }

  trades(request: TradesRequest): Promise<Trades> {
    return this.answer(request.signal, async (context) => {
      const { limit = DEFAULT_TRADE_LIMIT } = request
      if (!(limit >= 0)) throw new RangeError('limit must be zero or more')
      const result = await this.loadTrades(toRange(request), limit, context)
      if (result instanceof TooManyTradesError) throw result
      return result
    })
  }

  footprint(request: FootprintRequest): Promise<Footprint> {
    return this.answer(request.signal, async (context) => {
      const { bin } = this
      const { binSize } = this.info
      if (!bin || binSize === null) {
        throw new TapeTilesError('This dataset has no bins, so it cannot give a footprint')
      }
      const { timeframe } = request
      const step = toTimeframe(timeframe)
      if (step % toTimeframe('1m') !== 0) {
        throw new RangeError(`A footprint needs whole minutes, which "${timeframe}" is not`)
      }
      const range = alignRange(toRange(request), step)
      const pieces = await this.reader.find(bin, range, context)
      const builder = new FootprintBuilder(timeframe, step, binSize, range, this.scales)
      await this.reader.read([bin], pieces, context, ([rows]) => builder.add(rows))
      return builder.finish()
    })
  }

  close(): void {
    this.loader.close()
  }

  /** Runs one public call, and counts it as a cache hit when it needed no request. */
  private async answer<T>(
    signal: AbortSignal | undefined,
    load: (context: LoadContext) => Promise<T>,
  ): Promise<T> {
    this.loader.assertOpen()
    signal?.throwIfAborted()
    const context: LoadContext = { signal, background: false, usedNetwork: false }
    const result = await load(context)
    if (!context.usedNetwork) this.stats.cacheHits++
    return result
  }

  private async loadView(view: View, context: LoadContext): Promise<Bars | Trades> {
    if (this.mayShowTrades(view)) {
      // The footers turn a guess per file into a much better one per row group.
      await this.reader.find(this.trade, view.range, context)
      if (this.mayShowTrades(view)) {
        const trades = await this.loadTrades(view.range, view.maxTrades, context)
        if (!(trades instanceof TooManyTradesError)) return trades
      }
    }
    const level = this.levels[this.levelFor(view)] as StoredLevel
    const range = alignRange(view.range, level.step)
    return this.loadBars(level, level.name, level.step, range, false, context)
  }

  private peekTrades(view: View): Trades | null {
    if (!this.mayShowTrades(view)) return null
    const pieces = this.reader.findCached(this.trade, view.range)
    if (!pieces) return null
    const builder = this.tradeBuilder(view.range, pieces, view.maxTrades)
    const complete = this.reader.readCached([this.trade], pieces, ([rows]) => builder.add(rows))
    return complete && builder.count <= view.maxTrades ? builder.finish() : null
  }

  private peekBars(view: View): Bars | null {
    for (const level of this.levels.slice(this.levelFor(view))) {
      const range = alignRange(view.range, level.step)
      const pieces = this.reader.findCached(level.bars, range)
      if (!pieces) continue
      const builder = new BarBuilder(level.name, level.step, range, this.scales, false)
      if (this.reader.readCached([level.bars], pieces, ([rows]) => builder.addBars(rows))) {
        return builder.finish()
      }
    }
    return null
  }

  private async loadBars(
    level: StoredLevel,
    timeframe: string,
    step: number,
    range: Range,
    notional: boolean,
    context: LoadContext,
  ): Promise<Bars> {
    const pieces = await this.reader.find(level.bars, range, context)
    const builder = new BarBuilder(timeframe, step, range, this.scales, notional)
    const tables: [Table<BarRows>, Table<Uint32Array>?] = notional
      ? [level.bars, level.notional]
      : [level.bars]
    await this.reader.read<[BarRows, Uint32Array?]>(tables, pieces, context, ([rows, totals]) =>
      builder.addBars(rows, totals),
    )
    return builder.finish()
  }

  /** Builds bars from single trades, for a timeframe that no stored level divides. */
  private async buildBars(
    timeframe: string,
    step: number,
    range: Range,
    notional: boolean,
    context: LoadContext,
  ): Promise<Bars> {
    const pieces = await this.reader.find(this.trade, range, context)
    const builder = new BarBuilder(timeframe, step, range, this.scales, notional)
    await this.reader.read([this.trade], pieces, context, ([rows]) => builder.addTrades(rows))
    return builder.finish()
  }

  /** Returns the error instead of throwing it, because `view` answers with bars then. */
  private async loadTrades(
    range: Range,
    limit: number,
    context: LoadContext,
  ): Promise<Trades | TooManyTradesError> {
    const inFiles = countEnclosed(overlapping(this.trade.files, range), range)
    if (inFiles > limit) return new TooManyTradesError(limit, inFiles)
    const pieces = await this.reader.find(this.trade, range, context)
    const inGroups = countEnclosed(
      pieces.map(({ group }) => group),
      range,
    )
    if (inGroups > limit) return new TooManyTradesError(limit, inGroups)

    const builder = this.tradeBuilder(range, pieces, limit)
    await this.reader.read([this.trade], pieces, context, ([rows]) => builder.add(rows))
    if (builder.count > limit) return new TooManyTradesError(limit, builder.count)
    return builder.finish()
  }

  private tradeBuilder(range: Range, pieces: Piece[], limit: number): TradeBuilder {
    return new TradeBuilder(range, this.scales, Math.min(countRows(pieces), Math.floor(limit)))
  }

  private mayShowTrades({ range, maxTrades }: View): boolean {
    return maxTrades > 0 && this.reader.estimateRows(this.trade, range) <= maxTrades
  }

  private levelFor({ range, width }: View): number {
    const steps = this.levels.map(({ step }) => step)
    return pickLevel(steps, range.to - range.from, width * MAX_BARS_PER_PIXEL)
  }
}

function toView(request: Omit<ViewRequest, 'signal'>): View {
  const { width, maxTrades = DEFAULT_VIEW_TRADES } = request
  if (!(width > 0 && width < Number.POSITIVE_INFINITY)) {
    throw new RangeError('width must be greater than zero')
  }
  if (!(maxTrades >= 0)) throw new RangeError('maxTrades must be zero or more')
  return { range: toRange(request), width, maxTrades }
}

/** One step in each direction: zoom in, zoom out, pan left and pan right. */
function neighbours({ from, to }: Range): Range[] {
  const span = to - from
  const quarter = Math.floor(span / 4)
  return [
    { from: from + quarter, to: to - quarter },
    { from: Math.max(from - 2 * quarter, 0), to: to + 2 * quarter },
    { from: Math.max(from - span, 0), to: from },
    { from: to, to: to + span },
  ]
}

function describe(manifest: Manifest, price: Scale): MarketInfo {
  const { symbol, base, quote, priceDecimals, qtyDecimals, first, last } = manifest
  const { trades, levels, bins, gaps, source } = manifest
  const files = [trades, ...levels, ...(bins ? [bins] : [])]
    .flatMap((table) => table.files)
    .map(({ path, bytes }) => ({ path, bytes }))
  return {
    symbol,
    base,
    quote,
    priceDecimals,
    qtyDecimals,
    first: toMillis(first),
    last: toMillis(last),
    end: toMillis(last + 1),
    trades: trades.rows,
    bytes: files.reduce((total, { bytes }) => total + bytes, 0),
    timeframes: levels.map(({ name }) => name),
    binSize: bins && price.bigint(BigInt(bins.binSize)),
    gaps: gaps.map((gap) => ({ ...gap, from: toMillis(gap.from), to: toMillis(gap.to) })),
    source,
    files,
  }
}

/** Accepts a relative address in a page or worker, as `fetch` does. */
function resolveUrl(url: string | URL): URL {
  const base = globalThis.document?.baseURI ?? globalThis.location?.href
  try {
    return new URL(url, base)
  } catch (cause) {
    throw new TypeError(`"${url}" is not a valid address for a manifest`, { cause })
  }
}
