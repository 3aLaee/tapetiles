import { describe, expect, it, vi } from 'vitest'
import { ByteRanges } from '../src/data/byte-ranges'
import { formatBytes, formatPrice, formatQuantity } from '../src/format'
import { actionFor, type KeyActions } from '../src/input/keyboard'
import { formatInterval, formatStep } from '../src/time'
import { codeFor } from '../src/ui/snippet'
import { fileRows } from '../src/ui/tile-index'
import { parseRange } from '../vite/dataset'
import { randomFrom } from './data'

describe('downloaded byte ranges', () => {
  it('agrees with ticking off every byte', () => {
    const random = randomFrom(3)
    const ranges = new ByteRanges()
    const bytes = new Set<number>()
    for (let i = 0; i < 60; i++) {
      const start = Math.floor(random() * 900)
      const end = start + Math.floor(random() * 40)
      ranges.add(start, end)
      for (let byte = start; byte < end; byte++) bytes.add(byte)
      expect(ranges.bytes).toBe(bytes.size)
    }
    ranges.ranges.slice(1).forEach(([start], index) => {
      expect(start).toBeGreaterThan(ranges.ranges[index]?.[1] ?? Number.POSITIVE_INFINITY)
    })
  })

  it('joins neighbours and ignores nonsense', () => {
    const ranges = new ByteRanges()
    ranges.add(0, 10)
    ranges.add(10, 20)
    ranges.add(5, 5)
    ranges.add(9, 3)
    ranges.add(Number.NaN, 4)
    expect(ranges.ranges).toEqual([[0, 20]])
  })
})

describe('the strip of files', () => {
  it('goes from long bars to single trades, whatever order the manifest has', () => {
    const file = (path: string): { path: string; bytes: number } => ({ path, bytes: 1 })
    const rows = fileRows({
      timeframes: ['1s', '1m', '1d'],
      files: [
        file('trades/2024-01.parquet'),
        file('bins/1m/2024.parquet'),
        file('bars/1s/2024-01.parquet'),
        file('bars/1d/all.parquet'),
        file('bars/1m/2023.parquet'),
        file('bars/1m/2024.parquet'),
      ],
    })
    expect(rows.map((row) => [row.label, row.files.length])).toEqual([
      ['1d', 1],
      ['1m', 2],
      ['1s', 1],
      ['trades', 1],
      ['by price', 1],
    ])
  })
})

describe('byte ranges of the development server', () => {
  it.each([
    ['bytes=0-99', { start: 0, end: 99 }],
    ['bytes=900-', { start: 900, end: 999 }],
    ['bytes=-100', { start: 900, end: 999 }],
    ['bytes=-5000', { start: 0, end: 999 }],
    ['bytes=990-5000', { start: 990, end: 999 }],
    ['bytes=1000-', 'unsatisfiable'],
    ['bytes=-0', 'unsatisfiable'],
    ['bytes=5-2', 'unsatisfiable'],
    ['bytes=0-1,5-6', null],
    ['bytes=-', null],
    ['items=0-1', null],
    [undefined, null],
  ])('reads %s of a file of 1000 bytes', (header, expected) => {
    expect(parseRange(header, 1_000)).toEqual(expected)
  })
})

describe('the code sample', () => {
  it('keeps a hostile address inside its string', () => {
    const address =
      'https://a.example/"); alert(1); ("\
.json'
    const code = codeFor(address, { from: 0, to: 1_000 }, 800.4)
    const quoted = /open\((".*")\)$/m.exec(code)?.[1] ?? ''
    expect(JSON.parse(quoted)).toBe(address)
    expect(code).toContain("from: new Date('1970-01-01T00:00:00.000Z')")
    expect(code).toContain('width: 800,')
  })
})

describe('keys', () => {
  const run = (key: string, shift = false, focused = true): [string, unknown][] => {
    const calls: [string, unknown][] = []
    const actions = new Proxy({} as KeyActions, {
      get: (_, name: string) => (value: unknown) => calls.push([name, value]),
    })
    actionFor(key, shift, focused)?.(actions)
    return calls
  }

  it('covers moving, zooming, reading and leaving', () => {
    expect(run('ArrowRight')[0]?.[1]).toBeGreaterThan(0)
    expect(run('ArrowLeft')[0]?.[1]).toBeLessThan(0)
    expect(run('ArrowRight', true)[0]?.[1]).toBeGreaterThan(run('ArrowRight')[0]?.[1] as number)
    expect(run('+')[0]?.[1]).toBeLessThan(1)
    expect(run('-')[0]?.[1]).toBeGreaterThan(1)
    expect(['Home', 'End', '0', 'v', 'Escape'].map((key) => run(key)[0]?.[0])).toEqual([
      'toStart',
      'toEnd',
      'showAll',
      'toggleFootprint',
      'dismiss',
    ])
    expect([run(','), run('.')]).toEqual([[['step', -1]], [['step', 1]]])
  })

  it('keeps single letters to the focused chart and leaves other keys alone', () => {
    expect(run('v', false, false)).toEqual([])
    expect(run('ArrowLeft', false, false)).toHaveLength(1)
    expect(actionFor('Tab', false, true)).toBeNull()
    expect(actionFor('Enter', false, true)).toBeNull()
  })
})

describe('numbers and times in words', () => {
  it('writes stored digits in full', () => {
    expect(formatPrice(2_300.5, 2)).toBe('2,300.50')
    expect(formatQuantity(0.000001, 6)).toBe('0.000001')
    expect(formatQuantity(1_250, 6)).toBe('1,250')
  })

  it('says so when a number cannot hold every stored digit', () => {
    expect(formatPrice(Number('0.900123456789012345'), 18)).toBe('\u22480.900123456789012')
    expect(formatPrice(60_000, 12)).toBe('\u224860,000')
    expect(formatPrice(0.000000000000012345, 18)).toBe('0.000000000000012345')
    expect(formatQuantity(Number('1234567890.12345678'), 8)).toBe('\u22481,234,567,890.12346')
  })

  it('counts bytes in decimal units', () => {
    expect([0, 999, 1_000, 14_960, 999_499, 999_500, 1_845_000].map(formatBytes)).toEqual([
      '0 bytes',
      '999 bytes',
      '1.0 KB',
      '15 KB',
      '999 KB',
      '1.0 MB',
      '1.8 MB',
    ])
  })

  it('names steps in their largest whole unit', () => {
    expect([1, 100, 10_000, 1_800_000, 14_400_000, 86_400_000].map(formatStep)).toEqual([
      '1 millisecond',
      '100 milliseconds',
      '10 seconds',
      '30 minutes',
      '4 hours',
      '1 day',
    ])
  })

  it('names the day once when a range stays within it', () => {
    const at = (text: string): number => Date.parse(`${text}Z`)
    expect(formatInterval({ from: at('2024-01-20T06:00'), to: at('2024-01-20T08:30') })).toBe(
      '20 Jan 2024, 06:00 to 08:30',
    )
    expect(formatInterval({ from: at('2023-12-30T00:00'), to: at('2024-02-03T00:00') })).toBe(
      '30 Dec 2023 to 3 Feb 2024',
    )
  })

  it('does not depend on the time zone of the visitor', () => {
    vi.stubEnv('TZ', 'Pacific/Auckland')
    expect(new Date(0).getTimezoneOffset()).not.toBe(0)
    expect(formatStep(1_000)).toBe('1 second')
    expect(
      formatInterval({ from: Date.UTC(2024, 0, 20, 23), to: Date.UTC(2024, 0, 20, 23, 30) }),
    ).toBe('20 Jan 2024, 23:00 to 23:30')
    vi.unstubAllEnvs()
  })
})
