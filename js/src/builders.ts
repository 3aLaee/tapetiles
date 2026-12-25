import { Int64Column, Scale, Sum64, Sum128 } from './integers.js'
import type { BarRows, BinRows, TradeRows, Volumes } from './tables.js'
import { floorTo, type Range, toMillis } from './time.js'
import { type Bars, type Footprint, Side, type Trades } from './types.js'

/** How to turn the stored integers of a dataset into numbers. */
export interface Scales {
  price: Scale
  qty: Scale
  notional: Scale
}

const NO_BAR = -1
/** Room to start with, which is enough for most charts. */
const FIRST_ROWS = 1024
const NO_PRICES = new Int64Column(new BigInt64Array(0))
const WHOLE = new Scale(0)

/** Collects rows into bars of any length, using only the exact stored integers. */
export class BarBuilder {
  private output: Bars
  private readonly notional: Sum128 | null
  private readonly open = new Price()
  private readonly high = new Price()
  private readonly low = new Price()
  private readonly close = new Price()
  private readonly volumes = new VolumeSums()
  private start = NO_BAR
  private size = 0

  constructor(
    timeframe: string,
    private readonly step: number,
    private readonly range: Range,
    private readonly scales: Scales,
    withNotional: boolean,
  ) {
    const column = () => new Float64Array(FIRST_ROWS)
    this.notional = withNotional ? new Sum128() : null
    this.output = {
      kind: 'bars',
      timeframe,
      step: toMillis(step),
      time: column(),
      open: column(),
      high: column(),
      low: column(),
      close: column(),
      volumeBuy: column(),
      volumeSell: column(),
      volumeUnknown: column(),
      count: column(),
      ...(withNotional && { notional: column() }),
    }
  }

  addBars(rows: BarRows, notional?: Uint32Array): void {
    const [begin, end] = rowsIn(rows.ts, this.range)
    for (let row = begin; row < end; row++) {
      this.addPrices(rows.ts, rows.open, rows.high, rows.low, rows.close, row)
      this.volumes.add(rows, row)
      if (notional) this.notional?.add(notional, row)
    }
  }

  addTrades({ ts, price, qty, side }: TradeRows): void {
    const [begin, end] = rowsIn(ts, this.range)
    for (let row = begin; row < end; row++) {
      this.addPrices(ts, price, price, price, price, row)
      this.volumes.addTrade(qty, side[row] as number, row)
      this.notional?.addProduct(price, qty, row)
    }
  }

  finish(): Bars {
    this.finishBar()
    return resize(this.output, this.size)
  }

  private addPrices(
    ts: Int64Column,
    open: Int64Column,
    high: Int64Column,
    low: Int64Column,
    close: Int64Column,
    row: number,
  ): void {
    const start = floorTo(ts.number(row), this.step)
    if (start !== this.start) {
      this.finishBar()
      this.start = start
      this.open.set(open, row)
      this.high.set(high, row)
      this.low.set(low, row)
    } else {
      if (this.high.compare(high, row) < 0) this.high.set(high, row)
      if (this.low.compare(low, row) > 0) this.low.set(low, row)
    }
    this.close.set(close, row)
  }

  private finishBar(): void {
    if (this.start === NO_BAR) return
    this.output = reserve(this.output, this.size + 1)
    const { output, scales, notional } = this
    const at = this.size++
    output.time[at] = toMillis(this.start)
    output.open[at] = this.open.scaled(scales.price)
    output.high[at] = this.high.scaled(scales.price)
    output.low[at] = this.low.scaled(scales.price)
    output.close[at] = this.close.scaled(scales.price)
    this.volumes.flush(output, at, scales.qty)
    if (output.notional && notional) {
      output.notional[at] = notional.scaled(scales.notional)
      notional.reset()
    }
    this.start = NO_BAR
  }
}

/** Collects volume by price for each bar. */
export class FootprintBuilder {
  private output: Footprint
  private cells = new Map<number | bigint, Cell>()
  /** Cells of finished bars, kept for reuse because a long range needs very many. */
  private spare: Cell[] = []
  private start = NO_BAR
  private size = 0

  constructor(
    timeframe: string,
    private readonly step: number,
    binSize: number,
    private readonly range: Range,
    private readonly scales: Scales,
  ) {
    const column = () => new Float64Array(FIRST_ROWS)
    this.output = {
      kind: 'footprint',
      timeframe,
      step: toMillis(step),
      binSize,
      time: column(),
      price: column(),
      volumeBuy: column(),
      volumeSell: column(),
      volumeUnknown: column(),
      count: column(),
    }
  }

  add(rows: BinRows): void {
    const [begin, end] = rowsIn(rows.ts, this.range)
    for (let row = begin; row < end; row++) {
      const start = floorTo(rows.ts.number(row), this.step)
      if (start !== this.start) {
        this.finishBar()
        this.start = start
      }
      const key = rows.price.exact(row)
      let cell = this.cells.get(key)
      if (!cell) {
        cell = this.spare.pop() ?? { price: new Price(), volumes: new VolumeSums() }
        cell.price.set(rows.price, row)
        this.cells.set(key, cell)
      }
      cell.volumes.add(rows, row)
    }
  }

  finish(): Footprint {
    this.finishBar()
    return resize(this.output, this.size)
  }

  private finishBar(): void {
    const cells = [...this.cells.values()].sort((a, b) => a.price.compareTo(b.price))
    this.output = reserve(this.output, this.size + cells.length)
    const { output, scales } = this
    for (const { price, volumes } of cells) {
      const at = this.size++
      output.time[at] = toMillis(this.start)
      output.price[at] = price.scaled(scales.price)
      volumes.flush(output, at, scales.qty)
    }
    this.spare.push(...cells)
    this.cells.clear()
  }
}

/** Collects single trades and counts how many there are. */
export class TradeBuilder {
  private readonly output: Trades
  /** Trades seen, including those that did not fit. */
  count = 0

  constructor(
    private readonly range: Range,
    private readonly scales: Scales,
    private readonly capacity: number,
  ) {
    this.output = {
      kind: 'trades',
      time: new Float64Array(capacity),
      price: new Float64Array(capacity),
      qty: new Float64Array(capacity),
      side: new Uint8Array(capacity),
    }
  }

  add({ ts, price, qty, side }: TradeRows): void {
    const [begin, end] = rowsIn(ts, this.range)
    const { output, scales } = this
    const start = this.count
    this.count += end - begin
    if (this.count > this.capacity) return
    for (let row = begin, at = start; row < end; row++, at++) {
      output.time[at] = toMillis(ts.number(row))
      output.price[at] = price.scaled(row, scales.price)
      output.qty[at] = qty.scaled(row, scales.qty)
    }
    output.side.set(side.subarray(begin, end), start)
  }

  finish(): Trades {
    return resize(this.output, this.count)
  }
}

interface Cell {
  price: Price
  volumes: VolumeSums
}

interface VolumeOutput {
  volumeBuy: Float64Array
  volumeSell: Float64Array
  volumeUnknown: Float64Array
  count: Float64Array
}

class VolumeSums {
  private readonly buy = new Sum64()
  private readonly sell = new Sum64()
  private readonly unknown = new Sum64()
  private readonly count = new Sum64()

  add(rows: Volumes, row: number): void {
    this.buy.add(rows.volumeBuy, row)
    this.sell.add(rows.volumeSell, row)
    this.unknown.add(rows.volumeUnknown, row)
    this.count.add(rows.count, row)
  }

  addTrade(qty: Int64Column, side: number, row: number): void {
    const sum = side === Side.Buy ? this.buy : side === Side.Sell ? this.sell : this.unknown
    sum.add(qty, row)
    this.count.increment()
  }

  /** Writes the totals and starts again from zero. */
  flush(output: VolumeOutput, at: number, scale: Scale): void {
    output.volumeBuy[at] = this.buy.scaled(scale)
    output.volumeSell[at] = this.sell.scaled(scale)
    output.volumeUnknown[at] = this.unknown.scaled(scale)
    output.count[at] = this.count.scaled(WHOLE)
    for (const sum of [this.buy, this.sell, this.unknown, this.count]) sum.reset()
  }
}

/** A price that stays where it is stored, which keeps it exact without a BigInt. */
class Price {
  private column = NO_PRICES
  private row = 0

  set(column: Int64Column, row: number): void {
    this.column = column
    this.row = row
  }

  compare(column: Int64Column, row: number): number {
    return this.column.compare(this.row, column, row)
  }

  compareTo(other: Price): number {
    return this.compare(other.column, other.row)
  }

  scaled(scale: Scale): number {
    return this.column.scaled(this.row, scale)
  }
}

function rowsIn(ts: Int64Column, { from, to }: Range): [begin: number, end: number] {
  return [ts.lowerBound(from), ts.lowerBound(to)]
}

/**
 * Makes room for a number of rows. The size of an answer is only known at its end, and the
 * source can hold many times as many rows. Doubling keeps the copying cheap.
 */
function reserve<T extends { time: Float64Array }>(output: T, rows: number): T {
  const { length } = output.time
  return rows <= length ? output : resize(output, Math.max(rows, 2 * length))
}

/** Copies every column to a new length, which also gives back the memory that is not used. */
function resize<T extends object>(output: T, length: number): T {
  const entries = Object.entries(output).map(([name, value]) => {
    const isColumn = value instanceof Float64Array || value instanceof Uint8Array
    if (!isColumn || value.length === length) return [name, value]
    const column = value instanceof Uint8Array ? new Uint8Array(length) : new Float64Array(length)
    column.set(value.subarray(0, length))
    return [name, column]
  })
  return Object.fromEntries(entries) as T
}
