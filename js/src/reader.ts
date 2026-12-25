import type { Lease, LoadContext, Loader, Resource } from './loader.js'
import type { DataFile } from './manifest.js'
import { type RowGroup, readFooter } from './parquet.js'
import { decodeRows, type Table } from './tables.js'
import type { Range } from './time.js'

/** Files up to this size are fetched whole, which saves the round trip for the footer. */
const SMALL_FILE_BYTES = 128 * 1024
/** Compressed bytes to hold at once while working through a long range. */
const BATCH_BYTES = 8 * 2 ** 20
/** Rough memory use of one parsed row group entry. */
const FOOTER_BYTES_PER_GROUP = 1024

/** A row group that holds rows in the wanted range. */
export interface Piece {
  file: DataFile
  /** Position of the row group in the file. */
  index: number
  group: RowGroup
  /** The complete file, when it is already in memory. */
  whole: Uint8Array | null
}

interface Footer {
  groups: RowGroup[]
  whole: Uint8Array | null
}

/** Maps each table to what it decodes to. */
type Tables<T extends unknown[]> = { [K in keyof T]: Table<T[K]> }

/** Finds and reads the row groups of a table that overlap a time range. */
export class Reader {
  constructor(private readonly loader: Loader) {}

  async find(table: Table<unknown>, range: Range, context: LoadContext): Promise<Piece[]> {
    const files = overlapping(table.files, range)
    const { values, release } = await this.loader.load(
      files.map((file) => footerOf(table, file)),
      context,
    )
    release()
    return files.flatMap((file, index) => piecesOf(file, values[index] as Footer, range))
  }

  /** Like `find`, but gives up with null when a footer is not in memory. */
  findCached(table: Table<unknown>, range: Range): Piece[] | null {
    const pieces: Piece[] = []
    for (const file of overlapping(table.files, range)) {
      const footer = this.loader.cached(footerOf(table, file))
      if (!footer) return null
      pieces.push(...piecesOf(file, footer, range))
    }
    return pieces
  }

  /**
   * Hands over the rows of each piece in order. Long ranges are read in batches, so memory
   * use depends on the size of the answer and not on the size of the source.
   */
  async read<T extends unknown[]>(
    tables: Tables<T>,
    pieces: Piece[],
    context: LoadContext,
    visit: (rows: T) => void,
  ): Promise<void> {
    for (const batch of batches(tables, pieces)) {
      const lease: Lease<unknown> = await this.loader.load(resourcesOf(tables, batch), context)
      try {
        for (let at = 0; at < lease.values.length; at += tables.length) {
          await this.loader.pause(context.signal)
          visit(lease.values.slice(at, at + tables.length) as T)
        }
      } finally {
        lease.release()
      }
    }
  }

  /** Like `read`, but returns false without visiting anything when a piece is not in memory. */
  readCached<T extends unknown[]>(
    tables: Tables<T>,
    pieces: Piece[],
    visit: (rows: T) => void,
  ): boolean {
    const values: unknown[] = []
    for (const resource of resourcesOf(tables, pieces)) {
      const value = this.loader.cached(resource)
      if (value === undefined) return false
      values.push(value)
    }
    for (let at = 0; at < values.length; at += tables.length) {
      visit(values.slice(at, at + tables.length) as T)
    }
    return true
  }

  /**
   * Estimates the rows in a range, assuming that they are spread evenly within a row group,
   * or within a file as long as its footer is not in memory.
   */
  estimateRows(table: Table<unknown>, range: Range): number {
    let rows = 0
    for (const file of overlapping(table.files, range)) {
      const parts = this.loader.cached(footerOf(table, file))?.groups ?? [file]
      for (const part of parts) rows += part.rows * overlapShare(part, range)
    }
    return rows
  }
}

export function countRows(pieces: Piece[]): number {
  return pieces.reduce((total, { group }) => total + group.rows, 0)
}

/** Rows that are certain to be in the range, judged by the extent of each part alone. */
export function countEnclosed(parts: Pick<DataFile, 'rows' | 'first' | 'last'>[], range: Range) {
  return parts
    .filter(({ first, last }) => first >= range.from && last < range.to)
    .reduce((total, { rows }) => total + rows, 0)
}

export function overlapping<T extends { first: number; last: number }>(
  parts: T[],
  { from, to }: Range,
): T[] {
  return parts.filter(({ first, last }) => first < to && last >= from)
}

function overlapShare({ first, last }: { first: number; last: number }, range: Range): number {
  const end = last + 1
  const shared = Math.min(range.to, end) - Math.max(range.from, first)
  return Math.max(shared, 0) / (end - first)
}

function piecesOf(file: DataFile, { groups, whole }: Footer, range: Range): Piece[] {
  return groups
    .map((group, index) => ({ file, index, group, whole }))
    .filter(({ group }) => group.first < range.to && group.last >= range.from)
}

function footerOf(table: Table<unknown>, file: DataFile): Resource<Footer> {
  const small = file.bytes <= SMALL_FILE_BYTES
  return {
    key: file.path,
    file,
    start: small ? 0 : file.bytes - file.footerBytes,
    end: file.bytes,
    decode: (bytes, whole) => {
      const groups = readFooter(bytes, file, table)
      const size = groups.length * FOOTER_BYTES_PER_GROUP + (whole?.length ?? 0)
      return { value: { groups, whole }, bytes: size }
    },
  }
}

function resourcesOf<T extends unknown[]>(tables: Tables<T>, pieces: Piece[]) {
  return pieces.flatMap((piece) => tables.map((table) => rowsOf(table, piece)))
}

function rowsOf<T>(table: Table<T>, { file, index, group, whole }: Piece): Resource<T> {
  const { start, end } = extentOf(table, group)
  return {
    key: `${file.path}#${index}.${table.from}`,
    file,
    start,
    end,
    local: whole?.subarray(start, end),
    decode: (bytes) => ({
      value: decodeRows(table, file, group, index, bytes),
      bytes: group.rows * table.bytesPerRow,
    }),
  }
}

/** Column chunks follow each other in the file, so the loaded columns are one byte range. */
function extentOf(table: Table<unknown>, { chunks }: RowGroup): { start: number; end: number } {
  return {
    start: chunks[table.from]?.start as number,
    end: chunks[table.to - 1]?.end as number,
  }
}

function* batches<T extends unknown[]>(tables: Tables<T>, pieces: Piece[]): Generator<Piece[]> {
  let batch: Piece[] = []
  let bytes = 0
  for (const piece of pieces) {
    batch.push(piece)
    for (const table of tables) {
      const { start, end } = extentOf(table, piece.group)
      bytes += end - start
    }
    if (bytes >= BATCH_BYTES) {
      yield batch
      batch = []
      bytes = 0
    }
  }
  if (batch.length > 0) yield batch
}
