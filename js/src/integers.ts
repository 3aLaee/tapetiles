const WORD = 2 ** 32
const MAX_SAFE = Number.MAX_SAFE_INTEGER
/** Additions of 32-bit words that a double can hold before it could lose a digit. */
const SAFE_ADDITIONS = 2 ** 20
/** Largest power of ten that a double holds exactly. */
const MAX_EXACT_POWER = 22

/** Turns stored integers into the nearest double of the decimal they stand for. */
export class Scale {
  private readonly divisor: number

  constructor(private readonly decimals: number) {
    this.divisor = decimals <= MAX_EXACT_POWER ? 10 ** decimals : Number.NaN
  }

  /** The integer is `high * 2^32 + low`. Each part must be exact, but `low` may exceed 32 bits. */
  words(high: number, low: number): number {
    const value = high * WORD + low
    const exact = value <= MAX_SAFE && value >= -MAX_SAFE
    // One division of two exact doubles is correctly rounded. Anything else would round twice.
    if (exact && this.decimals <= MAX_EXACT_POWER) return value / this.divisor
    return this.bigint(BigInt(high) * BigInt(WORD) + BigInt(low))
  }

  bigint(value: bigint): number {
    return Number(`${value}e-${this.decimals}`)
  }
}

/**
 * A column of signed 64-bit integers. It is read as 32-bit halves, because creating a
 * BigInt per value is many times slower. Like every JavaScript engine that runs in a
 * browser, it assumes a little-endian machine.
 */
export class Int64Column {
  readonly high: Int32Array
  readonly low: Uint32Array

  constructor(private readonly values: BigInt64Array) {
    this.high = new Int32Array(values.buffer, values.byteOffset, values.length * 2)
    this.low = new Uint32Array(values.buffer, values.byteOffset, values.length * 2)
  }

  get length(): number {
    return this.values.length
  }

  /** Exact up to 2^53, and the nearest double beyond. */
  number(index: number): number {
    return (this.high[index * 2 + 1] as number) * WORD + (this.low[index * 2] as number)
  }

  /** A number when that is exact, otherwise a BigInt. Usable as a `Map` key. */
  exact(index: number): number | bigint {
    const value = this.number(index)
    return value <= MAX_SAFE && value >= -MAX_SAFE ? value : (this.values[index] as bigint)
  }

  scaled(index: number, scale: Scale): number {
    return scale.words(this.high[index * 2 + 1] as number, this.low[index * 2] as number)
  }

  /** Orders two values like a sort comparator, exactly at any size. */
  compare(index: number, other: Int64Column, otherIndex: number): number {
    return (
      (this.high[index * 2 + 1] as number) - (other.high[otherIndex * 2 + 1] as number) ||
      (this.low[index * 2] as number) - (other.low[otherIndex * 2] as number)
    )
  }

  /** First index whose value is `target` or more. The column must be sorted. */
  lowerBound(target: number): number {
    let low = 0
    let high = this.length
    while (low < high) {
      const middle = (low + high) >>> 1
      if (this.number(middle) < target) low = middle + 1
      else high = middle
    }
    return low
  }
}

/** Exact running total of 64-bit integers. */
export class Sum64 {
  private high = 0
  private low = 0
  private additions = 0

  reset(): void {
    this.high = 0
    this.low = 0
    this.additions = 0
  }

  add(column: Int64Column, index: number): void {
    this.high += column.high[index * 2 + 1] as number
    this.low += column.low[index * 2] as number
    if (++this.additions === SAFE_ADDITIONS) this.carry()
  }

  increment(): void {
    this.low += 1
    if (++this.additions === SAFE_ADDITIONS) this.carry()
  }

  scaled(scale: Scale): number {
    return scale.words(this.high, this.low)
  }

  private carry(): void {
    this.high += Math.floor(this.low / WORD)
    this.low %= WORD
    this.additions = 1
  }
}

/** Words per value in a column of 128-bit integers, most significant first. */
export const WORDS_128 = 4

/** Exact running total of non-negative 128-bit integers. */
export class Sum128 {
  private readonly words = new Float64Array(WORDS_128)
  private additions = 0

  reset(): void {
    this.words.fill(0)
    this.additions = 0
  }

  add(column: Uint32Array, index: number): void {
    const { words } = this
    const start = index * WORDS_128
    for (let word = 0; word < WORDS_128; word++) {
      words[word] = (words[word] as number) + (column[start + word] as number)
    }
    this.added()
  }

  addProduct(left: Int64Column, right: Int64Column, index: number): void {
    const { words } = this
    const product = left.number(index) * right.number(index)
    if (product <= MAX_SAFE) {
      words[2] = (words[2] as number) + Math.floor(product / WORD)
      words[3] = (words[3] as number) + (product % WORD)
    } else {
      let rest = BigInt(left.exact(index)) * BigInt(right.exact(index))
      for (let word = WORDS_128 - 1; word >= 0; word--) {
        words[word] = (words[word] as number) + Number(rest & 0xffff_ffffn)
        rest >>= 32n
      }
    }
    this.added()
  }

  scaled(scale: Scale): number {
    const [first, second, third, fourth] = this.words as unknown as [number, number, number, number]
    if (first === 0 && second === 0) return scale.words(third, fourth)
    const words = [first, second, third, fourth]
    return scale.bigint(words.reduce((total, word) => (total << 32n) + BigInt(word), 0n))
  }

  private added(): void {
    if (++this.additions < SAFE_ADDITIONS) return
    const { words } = this
    for (let word = WORDS_128 - 1; word > 0; word--) {
      const value = words[word] as number
      words[word - 1] = (words[word - 1] as number) + Math.floor(value / WORD)
      words[word] = value % WORD
    }
    this.additions = 1
  }
}
