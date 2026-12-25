import { expect, test } from 'vitest'
import type { Loader } from '../src/loader.js'
import type { DataFile } from '../src/manifest.js'
import { countEnclosed, Reader } from '../src/reader.js'
import type { Table } from '../src/tables.js'

const file = { path: 'trades', rows: 1000, first: 0, last: 999 } as DataFile
const table = { files: [file] } as Table<unknown>

/** Nine tenths of the trades happened in the first tenth of the time. */
const footer = {
  groups: [
    { rows: 900, first: 0, last: 99, chunks: [] },
    { rows: 100, first: 100, last: 999, chunks: [] },
  ],
  whole: null,
}

const readerWith = (cached: unknown) => new Reader({ cached: () => cached } as unknown as Loader)

test('row group statistics correct an estimate that the file alone gets wrong', () => {
  const start = { from: 0, to: 100 }
  expect(readerWith(undefined).estimateRows(table, start)).toBeCloseTo(100)
  expect(readerWith(footer).estimateRows(table, start)).toBeCloseTo(900)
  expect(readerWith(footer).estimateRows(table, { from: 50, to: 550 })).toBeCloseTo(500)
  expect(readerWith(footer).estimateRows(table, { from: 1000, to: 2000 })).toBe(0)
})

test('only parts that lie inside from end to end are certain to count', () => {
  const { groups } = footer
  expect(countEnclosed(groups, { from: 0, to: 1000 })).toBe(1000)
  // The range excludes its end, and with it the last row.
  expect(countEnclosed(groups, { from: 0, to: 999 })).toBe(900)
  expect(countEnclosed(groups, { from: 1, to: 1000 })).toBe(100)
})
