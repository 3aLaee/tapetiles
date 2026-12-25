import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { manifestUrl, parseMoments, webLink } from '../src/data/source'

const PAGE = 'https://demo.example/tapetiles/?data=x'
const FALLBACK = './data/synthetic/manifest.json'

describe('the dataset address', () => {
  const pick = (requested: string | null): string => manifestUrl(requested, FALLBACK, PAGE).href

  it('falls back to the dataset set at build time', () => {
    expect(pick(null)).toBe('https://demo.example/tapetiles/data/synthetic/manifest.json')
    expect(pick('  ')).toBe('https://demo.example/tapetiles/data/synthetic/manifest.json')
  })

  it('accepts a path on this site and a full address elsewhere', () => {
    expect(pick('other/manifest.json')).toBe('https://demo.example/tapetiles/other/manifest.json')
    expect(pick('/other/manifest.json')).toBe('https://demo.example/other/manifest.json')
    expect(pick('https://files.example/a/manifest.json')).toBe(
      'https://files.example/a/manifest.json',
    )
    expect(pick('http://localhost:9000/manifest.json')).toBe('http://localhost:9000/manifest.json')
  })

  it.each([
    'javascript:alert(1)',
    'data:application/json,{}',
    'blob:https://demo.example/1',
    'file:///etc/passwd',
    'ftp://files.example/manifest.json',
    '//files.example/manifest.json',
    '\\\\files.example\\manifest.json',
    '/\\files.example/manifest.json',
    '\t//files.example/manifest.json',
    'https://name:secret@files.example/manifest.json',
    'https://demo.example@files.example/manifest.json',
    'https://',
  ])('refuses %j', (requested) => {
    expect(() => pick(requested)).toThrow()
  })
})

describe('links from a dataset', () => {
  it('allows full https addresses only', () => {
    expect(webLink('https://prices.example/terms')).toBe('https://prices.example/terms')
    for (const address of [
      'http://prices.example/terms',
      'javascript:alert(1)',
      'data:text/html,x',
      '//prices.example/terms',
      '/relative',
      '',
      null,
    ]) {
      expect(webLink(address)).toBeNull()
    }
  })
})

describe('moments', () => {
  const good = {
    title: 'Crash',
    note: 'The price falls.',
    from: '2024-01-18T00:00:00Z',
    to: '2024-01-23T00:00:00Z',
  }

  it('reads the file that ships with the synthetic dataset', () => {
    const file = new URL('../datasets/synthetic/moments.json', import.meta.url)
    const [crash, halt] = parseMoments(JSON.parse(readFileSync(file, 'utf8')))
    const inside = (day: number, view?: { from: number; to: number }): boolean =>
      view !== undefined && view.from < day && view.to > day
    expect(inside(Date.UTC(2024, 0, 20, 12), crash?.view)).toBe(true)
    expect(inside(Date.UTC(2024, 0, 10, 7), halt?.view)).toBe(true)
  })

  it('treats the closer look as optional', () => {
    expect(parseMoments({ moments: [good] })[0]?.closeup).toBeNull()
  })

  it.each([
    ['no list', {}],
    ['null', null],
    ['a list of nothing', { moments: [null] }],
    ['a missing title', { moments: [{ ...good, title: undefined }] }],
    ['a title that is not text', { moments: [{ ...good, title: { toString: 1 } }] }],
    ['a title that would push the page apart', { moments: [{ ...good, title: 'x'.repeat(41) }] }],
    ['a date that is not one', { moments: [{ ...good, from: 'yesterday' }] }],
    ['numbers for dates', { moments: [{ ...good, from: 0, to: 1 }] }],
    ['an end before the start', { moments: [{ ...good, to: good.from }] }],
    ['a broken closer look', { moments: [{ ...good, closeup: { from: good.from } }] }],
  ])('refuses %s', (_, input) => {
    expect(() => parseMoments(input)).toThrow()
  })

  it('takes no more than eight', () => {
    expect(parseMoments({ moments: Array(500).fill(good) })).toHaveLength(8)
  })
})
