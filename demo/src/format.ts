const cache = new Map<string, Intl.NumberFormat>()

function formatter(least: number, most: number): Intl.NumberFormat {
  const key = `${least}/${most}`
  let found = cache.get(key)
  if (!found) {
    found = new Intl.NumberFormat('en-US', {
      minimumFractionDigits: least,
      maximumFractionDigits: most,
    })
    cache.set(key, found)
  }
  return found
}

/** A number holds 15 digits for certain. A stored value with more has been rounded, so it says so. */
function formatStored(value: number, least: number, most: number): string {
  if (Math.abs(value) * 10 ** most <= Number.MAX_SAFE_INTEGER) {
    return formatter(least, most).format(value)
  }
  const digits = new Intl.NumberFormat('en-US', { maximumSignificantDigits: 15 })
  return `\u2248${digits.format(value)}`
}

export const formatPrice = (value: number, decimals: number): string =>
  formatStored(value, decimals, decimals)

export interface PriceDigits {
  /** Decimals of the dataset. */
  readonly all: number
  /** Decimals of the labels on the axis. */
  readonly axis: number
}

/**
 * The price at the crosshair with every digit where they fit. Otherwise it has two more than the
 * axis, which is all that one pixel can tell apart, and a sign that it is rounded.
 */
export function formatCrosshairPrice(
  price: number,
  { all, axis }: PriceDigits,
  fits: (text: string) => boolean,
): string {
  const text = formatPrice(price, all)
  const enough = axis + 2
  return enough >= all || fits(text) ? text : `\u2248${formatter(enough, enough).format(price)}`
}

/** Every stored digit, without trailing zeros. */
export const formatQuantity = (value: number, decimals: number): string =>
  formatStored(value, 0, decimals)

/** Three significant digits, for labels where the exact value is given elsewhere. */
export function formatRounded(value: number): string {
  return new Intl.NumberFormat('en-US', {
    maximumSignificantDigits: 3,
    notation: value >= 10_000 ? 'compact' : 'standard',
  }).format(value)
}

export const formatCount = (value: number): string => formatter(0, 0).format(value)

const BYTE_UNITS = ['KB', 'MB', 'GB', 'TB'] as const

/** Decimal units, as used for file sizes: 1 KB is 1,000 bytes. */
export function formatBytes(bytes: number): string {
  if (bytes < 1_000) return `${bytes} bytes`
  let value = bytes / 1_000
  let unit = 0
  while (value >= 999.5 && unit < BYTE_UNITS.length - 1) {
    value /= 1_000
    unit++
  }
  return `${value < 9.95 ? value.toFixed(1) : value.toFixed(0)} ${BYTE_UNITS[unit]}`
}
