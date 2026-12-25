/** A moment: milliseconds since 1970-01-01 UTC, or a `Date`. Fractions of a millisecond are kept. */
export type Time = number | Date

/** Half-open time range: `from` is included, `to` is not. */
export interface TimeRange {
  from: Time
  to: Time
}

/** One completed HTTP range request. */
export interface FetchEvent {
  /** File path as written in the manifest. */
  path: string
  /** First byte fetched. */
  start: number
  /** One past the last byte fetched. */
  end: number
  /** Total size of the file. */
  size: number
  /** Milliseconds from request to last byte. */
  duration: number
}

export interface OpenOptions {
  /** Cancels opening. It has no effect once the market is open. */
  signal?: AbortSignal
  /** Extra headers for every request, such as authorization. */
  headers?: Record<string, string>
  /** Replacement for the global `fetch`. */
  fetch?: typeof fetch
  /** Memory for downloaded data, in bytes. Default 64 MiB. */
  cacheBytes?: number
  /**
   * Called after every completed request for a data file. The manifest is not reported.
   * An error thrown here becomes an uncaught error of the page and does not fail the load.
   */
  onFetch?: (event: FetchEvent) => void
}

export interface MarketInfo {
  symbol: string
  base: string | null
  quote: string | null
  priceDecimals: number
  qtyDecimals: number
  /** Time of the first trade, in milliseconds. */
  first: number
  /** Time of the last trade, in milliseconds. */
  last: number
  /** First moment after the last trade, in milliseconds. `first` to `end` holds every trade. */
  end: number
  /** Number of trades. */
  trades: number
  /** Total size of the data files. */
  bytes: number
  /** Stored bar levels, finest first, such as `1m`. */
  timeframes: string[]
  /** Price step of the stored footprint, or null when there is none. */
  binSize: number | null
  gaps: Gap[]
  /** Text from the manifest. Check that `url` starts with `https:` before linking to it. */
  source: {
    name: string
    /** The trades were generated and never happened. Say so wherever you show them. */
    synthetic: boolean
    url: string | null
    licence: string | null
    attribution: string | null
  }
  files: { path: string; bytes: number }[]
}

/** A period known to be incomplete. */
export interface Gap {
  from: number
  to: number
  /** `halt`: the market was closed. `missing`: trades may be absent from the data. */
  kind: 'halt' | 'missing'
  note: string | null
}

/**
 * Bars as columns of equal length. Periods without trades have no bar.
 *
 * Prices and volumes are the stored exact integers divided once by a power of ten.
 */
export interface Bars {
  kind: 'bars'
  timeframe: string
  /** Bar length in milliseconds. */
  step: number
  /** Start of each bar, in milliseconds. */
  time: Float64Array
  open: Float64Array
  high: Float64Array
  low: Float64Array
  close: Float64Array
  volumeBuy: Float64Array
  volumeSell: Float64Array
  volumeUnknown: Float64Array
  count: Float64Array
  /** Sum of price × quantity. Present only when requested. */
  notional?: Float64Array
}

export const Side = { Unknown: 0, Buy: 1, Sell: 2 } as const

/** Trades as columns of equal length, in the order they happened. */
export interface Trades {
  kind: 'trades'
  /** In milliseconds. Many trades can share one time. */
  time: Float64Array
  price: Float64Array
  qty: Float64Array
  /** Aggressor of each trade, as a `Side` value. */
  side: Uint8Array
}

/** Volume by price within each bar, sorted by time and then price. */
export interface Footprint {
  kind: 'footprint'
  timeframe: string
  step: number
  binSize: number
  /** Start of the bar each cell belongs to, in milliseconds. */
  time: Float64Array
  /** Lower edge of the price range. */
  price: Float64Array
  volumeBuy: Float64Array
  volumeSell: Float64Array
  volumeUnknown: Float64Array
  count: Float64Array
}

export interface ViewRequest extends TimeRange {
  /** Width of the chart in CSS pixels. */
  width: number
  /**
   * Show single trades when about this many or fewer are in range, and never more. Default 10,000.
   *
   * Counting would need a request, so the first check is an estimate that spreads the trades of
   * a file evenly over its time. It gets better once more of the file is known, so the same
   * request can give bars first and trades later, above all in a quiet period.
   */
  maxTrades?: number
  signal?: AbortSignal
}

/** The range is not limited, so a fine timeframe over a long range loads a lot of data. */
export interface BarsRequest extends TimeRange {
  /** Any whole number of `s`, `m`, `h` or `d`, such as `7m`. */
  timeframe: string
  /** Also load the sum of price × quantity, needed for VWAP. */
  notional?: boolean
  signal?: AbortSignal
}

export interface TradesRequest extends TimeRange {
  /** Fails with `TooManyTradesError` rather than cut the result short. Default 50,000. */
  limit?: number
  signal?: AbortSignal
}

export interface FootprintRequest extends TimeRange {
  /** A whole number of minutes, hours or days. */
  timeframe: string
  signal?: AbortSignal
}

export interface Stats {
  /** Completed requests, including the manifest. */
  requests: number
  /** Body bytes received, including failed attempts. HTTP headers and compression are not visible here. */
  bytes: number
  /** Loads answered from memory. */
  cacheHits: number
}

export interface Market {
  readonly info: MarketInfo
  readonly stats: Readonly<Stats>
  /** Bars or trades, whichever suits the range and width. A range without trades gives empty trades. */
  view(request: ViewRequest): Promise<Bars | Trades>
  /**
   * The best answer available without a request, or null. It may be coarser than what
   * `view` would return, so draw it at once and replace it when `view` resolves.
   */
  peek(request: Omit<ViewRequest, 'signal'>): Bars | Trades | null
  /** Loads what neighbouring pans and zooms would need. Never rejects. */
  prefetch(request: ViewRequest): Promise<void>
  /** Bars whose start lies in the range, plus the bar already running at `from`. */
  bars(request: BarsRequest): Promise<Bars>
  trades(request: TradesRequest): Promise<Trades>
  /** Rejects when the dataset has no bins. */
  footprint(request: FootprintRequest): Promise<Footprint>
  /** Cancels running requests and frees memory. Later calls reject. */
  close(): void
}
