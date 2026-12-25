import { describe, expect, test } from 'vitest'
import { CorruptFileError } from '../src/index.js'
import { type DataFile, parseManifest } from '../src/manifest.js'
import { readFooter } from '../src/parquet.js'
import {
  barTable,
  binTable,
  decodeRows,
  notionalTable,
  type Table,
  tradeTable,
} from '../src/tables.js'
import { readFixture } from './support/server.js'

const manifest = parseManifest(readFixture('manifest.json').toString())
const [, , minutes] = manifest.levels
if (!minutes || !manifest.bins) throw new Error('The fixture has no 1m bars or no bins')

function lastFile({ files }: Table<unknown>): DataFile {
  const file = files.at(-1)
  if (!file) throw new Error('The table has no files')
  return file
}

function decodeFile(table: Table<unknown>, bytes: Uint8Array): unknown[] {
  const file = lastFile(table)
  const footer = bytes.subarray(file.bytes - file.footerBytes)
  return readFooter(footer, file, table).map((group, index) => {
    const start = group.chunks[table.from]?.start
    const end = group.chunks[table.to - 1]?.end
    return decodeRows(table, file, group, index, bytes.subarray(start, end))
  })
}

const tables: [string, Table<unknown>][] = [
  ['trades', tradeTable(manifest)],
  ['bars', barTable(manifest, minutes)],
  ['notional', notionalTable(manifest, minutes)],
  ['bins', binTable(manifest, manifest.bins)],
]

test.each(tables)('random damage to %s gives a clear error or valid rows', (_, table) => {
  const original = readFixture(lastFile(table).path)
  expect(decodeFile(table, original)).toHaveLength(1)

  let state = 2024
  const random = (below: number) => {
    state = (Math.imul(state, 1_664_525) + 1_013_904_223) >>> 0
    return Math.floor((state / 2 ** 32) * below)
  }
  let failures = 0
  for (let round = 0; round < 400; round++) {
    const bytes = Uint8Array.from(original)
    // Every other round aims at the footer, which is small but steers everything else.
    const start = round % 2 === 0 ? 0 : bytes.length - 600
    for (let flips = 1 + random(4); flips > 0; flips--) {
      bytes[start + random(bytes.length - start)] = random(256)
    }
    try {
      decodeFile(table, bytes)
    } catch (error) {
      failures++
      if (!(error instanceof CorruptFileError)) throw error
    }
  }
  expect(failures).toBeGreaterThan(100)
})

/** A footer whose bytes were changed, with a manifest entry that agrees with it. */
function rewriteFooter(file: DataFile, change: (footer: string) => string) {
  const metadata = readFixture(file.path).subarray(file.bytes - file.footerBytes, -8)
  const changed = change(metadata.toString('latin1'))
  const tail = Buffer.alloc(8)
  tail.writeUInt32LE(changed.length)
  tail.write('PAR1', 4)
  const footer = Buffer.concat([Buffer.from(changed, 'latin1'), tail])
  const bytes = file.bytes - file.footerBytes + footer.length
  return { footer, file: { ...file, bytes, footerBytes: footer.length } }
}

test.each([
  ['trades', 16_384],
  ['bars', 4_096],
  ['notional', 4_096],
  ['bins', 8_192],
])('%s have at most %i rows per group, whatever the file claims', (name, limit) => {
  const table = tables.find(([other]) => other === name)?.[1] as Table<unknown>
  /** A 64-bit count in Thrift's compact form, after the byte that announces it. */
  const count = (rows: number) => {
    const bytes = [0x16]
    for (let rest = rows * 2; ; rest = Math.floor(rest / 128)) {
      if (rest < 128) return String.fromCharCode(...bytes, rest)
      bytes.push((rest % 128) | 128)
    }
  }
  const claim = (rows: number) => {
    const { rows: real } = lastFile(table)
    const { footer, file } = rewriteFooter(lastFile(table), (text) =>
      text.replaceAll(count(real), count(rows)),
    )
    return () => readFooter(footer, { ...file, rows }, table)
  }
  expect(claim(limit)()).toMatchObject([{ rows: limit }])
  expect(claim(limit + 1)).toThrow(CorruptFileError)
  expect(claim(limit + 1)).toThrow(`lists ${limit + 1} rows, over the limit of ${limit}`)
  expect(claim(4_000_000_000)).toThrow(CorruptFileError)
})

describe('the time order of row groups', () => {
  /** Lets a row group start where the one before it starts or ends, according to the footer. */
  function moveStart(table: Table<unknown>, to: 'first' | 'last') {
    const file = table.files.find(({ rows }) => rows > table.groupRows) as DataFile
    const bytes = readFixture(file.path).subarray(file.bytes - file.footerBytes)
    const groups = readFooter(bytes, file, table)
    const index = groups.findIndex(({ first }, at) => first > (groups[at - 1]?.last ?? first))
    const stored = (time = 0) => {
      const value = Buffer.alloc(8)
      value.writeBigInt64LE(BigInt(time))
      return value.toString('latin1')
    }
    const changed = rewriteFooter(file, (text) =>
      text.replaceAll(stored(groups[index]?.first), stored(groups[index - 1]?.[to])),
    )
    return () => readFooter(changed.footer, changed.file, table)
  }

  test('a group must not start before the end of the one before it', () => {
    expect(moveStart(tradeTable(manifest), 'first')).toThrow(/row group 3 is not in time order/)
    expect(moveStart(barTable(manifest, minutes), 'first')).toThrow(/not in time order/)
  })

  test('only trades may share a time across the border', () => {
    expect(moveStart(tradeTable(manifest), 'last')).not.toThrow()
    expect(moveStart(barTable(manifest, minutes), 'last')).toThrow(/not in time order/)
  })
})
