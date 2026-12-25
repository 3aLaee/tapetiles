/** Base class of every error this library raises on purpose. */
export class TapeTilesError extends Error {
  override name = 'TapeTilesError'
}

/** The manifest is not valid JSON, breaks the layout rules, or uses an unsupported version. */
export class ManifestError extends TapeTilesError {
  override name = 'ManifestError'
}

/** A request failed for good, after any retries. */
export class RequestError extends TapeTilesError {
  override name = 'RequestError'
  readonly url: string
  /** HTTP status, or null when no usable response arrived. */
  readonly status: number | null

  constructor(message: string, url: string, status: number | null, options?: ErrorOptions) {
    super(`${message} (${url})`, options)
    this.url = url
    this.status = status
  }
}

/** A data file does not hold what the manifest and the layout promise. */
export class CorruptFileError extends TapeTilesError {
  override name = 'CorruptFileError'
  /** File path as written in the manifest. */
  readonly path: string

  constructor(path: string, reason: string, options?: ErrorOptions) {
    super(`${path}: ${reason}`, options)
    this.path = path
  }
}

/** The range holds more trades than the caller allowed. */
export class TooManyTradesError extends TapeTilesError {
  override name = 'TooManyTradesError'
  readonly limit: number
  /** Trades known to be in range. There can be more when the check stopped early. */
  readonly count: number

  constructor(limit: number, count: number) {
    super(`The range holds at least ${count} trades, which is over the limit of ${limit}`)
    this.limit = limit
    this.count = count
  }
}

/** The market was closed. */
export class ClosedError extends TapeTilesError {
  override name = 'ClosedError'

  constructor() {
    super('The market is closed')
  }
}
