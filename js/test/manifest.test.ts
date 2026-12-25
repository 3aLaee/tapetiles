import { describe, expect, test } from 'vitest'
import { ManifestError } from '../src/index.js'
import { parseManifest } from '../src/manifest.js'
import { fixtureManifest } from './support/server.js'

// biome-ignore lint/suspicious/noExplicitAny: these tests break the manifest on purpose.
type Change = (manifest: any) => void

function parseWith(change: Change) {
  const manifest = fixtureManifest()
  change(manifest)
  return () => parseManifest(JSON.stringify(manifest))
}

test('accepts the fixture and ignores unknown fields', () => {
  const plain = parseWith(() => {})()
  expect(plain.levels.map(({ name }) => name)).toEqual(['1s', '10s', '1m', '5m', '30m', '4h', '1d'])
  const extended = parseWith((manifest) => {
    manifest.added_later = { anything: true }
    manifest.trades.files[0].added_later = 1
    manifest.source.added_later = null
  })()
  expect(extended).toEqual(plain)
})

test('accepts a dataset without bins', () => {
  expect(parseWith((manifest) => (manifest.bins = null))().bins).toBeNull()
})

test('accepts gaps that touch, but not in the wrong order or on top of each other', () => {
  const withGaps = (...gaps: [from: number, to: number][]) =>
    parseWith((manifest) => {
      manifest.gaps = gaps.map(([from, to]) => ({ from, to, kind: 'missing', note: null }))
    })
  expect(withGaps([10, 20], [20, 30], [40, 50])().gaps).toHaveLength(3)
  expect(withGaps()().gaps).toEqual([])
  expect(withGaps([10, 20], [19, 30])).toThrow(/gaps\[1\] starts before the end/)
  expect(withGaps([10, 50], [20, 30])).toThrow(ManifestError)
  expect(withGaps([20, 30], [10, 20])).toThrow(ManifestError)
  expect(withGaps([10, 20], [10, 20])).toThrow(ManifestError)
})

test('names the format and version it cannot read', () => {
  expect(parseWith((manifest) => (manifest.format = 'pmtiles'))).toThrow(/format is "pmtiles"/)
  expect(parseWith((manifest) => (manifest.version = 2))).toThrow(/version 2 is not supported/)
  expect(parseWith((manifest) => (manifest.version = '1'))).toThrow(ManifestError)
})

test.each(['', 'not json', 'null', '[]', '"text"', '{}'])('rejects %j', (text) => {
  expect(() => parseManifest(text)).toThrow(ManifestError)
})

describe('rejects unsafe or misplaced paths', () => {
  const name = '2023-12-000-c30d6b327f71094e.parquet'
  test.each([
    `../trades/${name}`,
    `trades/../../${name}`,
    `trades/%2e%2e/${name}`,
    `/trades/${name}`,
    `//evil.example/trades/${name}`,
    `https://evil.example/trades/${name}`,
    `trades\\${name}`,
    `trades//${name}`,
    `trades/${name}?token=1`,
    `trades/${name}#part`,
    `trades/${name}\n`,
    `bars/1m/${name}`,
    'trades/2023-12.parquet',
    'javascript:alert(1)',
    '',
    null,
  ])('%j', (path) => {
    expect(parseWith((manifest) => (manifest.trades.files[0].path = path))).toThrow(ManifestError)
  })
})

describe('rejects contradictions', () => {
  const changes: Record<string, Change> = {
    'a wrong number of trades': (m) => m.trades.rows++,
    'a wrong number of bars': (m) => m.levels[2].rows--,
    'a wrong number of bins': (m) => m.bins.rows++,
    'files out of order': (m) => m.trades.files.reverse(),
    'overlapping bar files': (m) => (m.levels[2].files[1].first = m.levels[2].files[0].last),
    'a file listed twice': (m) => (m.trades.files[1] = m.trades.files[0]),
    'a file that ends before it starts': (m) => (m.trades.files[1].last = 5),
    'another start than the trades': (m) => m.first--,
    'another end than the trades': (m) => m.last++,
    'bars for another period': (m) => (m.levels[6].files[0].last += 86_400_000_000),
    'a level with the wrong step': (m) => (m.levels[2].step = 61_000_000),
    'levels out of order': (m) => m.levels.reverse(),
    'an unknown level name': (m) => (m.levels[2].name = '1M'),
    'no levels': (m) => (m.levels = []),
    'no trade files': (m) => (m.trades.files = []),
    'a footer larger than its file': (m) => (m.trades.files[0].footer_bytes = 36_049),
    'bins that are not a minute long': (m) => (m.bins.step = 1_000_000),
    'a bin size of zero': (m) => (m.bins.bin_size = 0),
    'too many decimals': (m) => (m.price_decimals = 19),
    'a fraction': (m) => (m.trades.files[0].bytes += 0.5),
    'a number as text': (m) => (m.first = String(m.first)),
    'a number that is not exact': (m) => (m.trades.files[0].bytes = 2 ** 60),
    'a gap that ends before it starts': (m) => (m.gaps[0].to = 0),
    'an unknown kind of gap': (m) => (m.gaps[0].kind = 'holiday'),
    'a missing source': (m) => delete m.source,
    'an empty symbol': (m) => (m.symbol = ''),
  }
  test.each(Object.entries(changes))('%s', (_, change) => {
    expect(parseWith(change)).toThrow(ManifestError)
  })
})
