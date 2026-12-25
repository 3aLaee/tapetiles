import { describe, expect, it } from 'vitest'
import { priceScale, timeScale } from '../src/view/ticks'

const at = (text: string): number => Date.parse(`${text}Z`)
const labels = (from: string, to: string, width = 1_000, gap = 90): string[] =>
  timeScale({ from: at(from), to: at(to) }, width, gap).ticks.map((tick) => tick.label)

describe('time ticks', () => {
  it('starts weeks on a Monday', () => {
    const { ticks } = timeScale(
      { from: at('2024-01-02T00:00'), to: at('2024-02-20T00:00') },
      700,
      90,
    )
    expect(ticks.map((tick) => tick.label)).toEqual([
      '8 Jan',
      '15 Jan',
      '22 Jan',
      '29 Jan',
      '5 Feb',
      '12 Feb',
      '19 Feb',
    ])
    expect(ticks.every((tick) => new Date(tick.time).getUTCDay() === 1)).toBe(true)
  })

  it('uses clock times within a day and names the day where it begins', () => {
    expect(labels('2024-01-19T18:00', '2024-01-20T12:00', 700)).toEqual([
      '18:00',
      '21:00',
      '20 Jan',
      '03:00',
      '06:00',
      '09:00',
    ])
  })

  it('follows calendar months and names the year in January', () => {
    expect(labels('2023-11-10T00:00', '2024-04-10T00:00', 600)).toEqual([
      'Dec',
      '2024',
      'Feb',
      'Mar',
      'Apr',
    ])
  })

  it('writes seconds and fractions only when they are needed', () => {
    expect(labels('2024-01-20T06:00:00', '2024-01-20T06:00:30', 500)[1]).toBe('06:00:10')
    expect(labels('2024-01-20T06:00:00', '2024-01-20T06:00:00.050', 500)[1]).toBe('06:00:00.010')
  })

  it('never crowds the labels, from ten milliseconds to forty years', () => {
    const from = at('2001-03-05T07:11:13')
    for (let span = 10; span < 40 * 365.25 * 86_400_000; span *= 1.7) {
      const { ticks } = timeScale({ from, to: from + span }, 1_000, 90)
      const gaps = ticks.slice(1).map((tick, i) => tick.time - (ticks[i]?.time ?? 0))
      // Months differ in length, so February may come a little closer than the average month.
      for (const gap of gaps) expect((gap / span) * 1_000).toBeGreaterThan(90 * 0.9)
      expect(ticks.length).toBeLessThan(13)
    }
  })

  it('covers the whole view with graduations that touch and alternate', () => {
    const view = { from: at('2024-01-19T18:07'), to: at('2024-01-20T12:31') }
    const { graduations } = timeScale(view, 700, 90)
    expect(graduations[0]?.from).toBeLessThanOrEqual(view.from)
    expect(graduations.at(-1)?.to).toBeGreaterThanOrEqual(view.to)
    graduations.slice(1).forEach((part, index) => {
      expect(part.from).toBe(graduations[index]?.to)
      expect(part.dark).toBe(!graduations[index]?.dark)
    })
  })

  it('keeps a graduation dark or light while the view slides', () => {
    const view = { from: at('2024-01-19T00:00'), to: at('2024-01-20T00:00') }
    const shifted = { from: view.from + 3_600_000 * 5, to: view.to + 3_600_000 * 5 }
    const shade = new Map(
      timeScale(view, 700, 90).graduations.map((part) => [part.from, part.dark]),
    )
    const common = timeScale(shifted, 700, 90).graduations.filter((part) => shade.has(part.from))
    expect(common.length).toBeGreaterThan(5)
    for (const part of common) expect(part.dark).toBe(shade.get(part.from))
  })

  it('ends where a double cannot count the finest steps any more', () => {
    const from = 8_000_000_000_000_000
    const { ticks, graduations } = timeScale({ from, to: from + 10 }, 1_000, 90)
    expect(ticks.length).toBeLessThan(12)
    expect(graduations.length).toBeLessThan(100)
  })

  it('ends for a range far longer than any market', () => {
    const { ticks, graduations } = timeScale({ from: 0, to: Number.MAX_SAFE_INTEGER }, 1_000, 90)
    expect(ticks.length).toBeLessThanOrEqual(1_000)
    expect(graduations.length).toBeLessThanOrEqual(1_000)
  })
})

describe('price ticks', () => {
  it('picks round prices', () => {
    expect(priceScale(1_712, 2_345, 500, 60, 2).ticks).toEqual([
      1_800, 1_900, 2_000, 2_100, 2_200, 2_300,
    ])
    expect(priceScale(98, 131, 400, 60, 2).ticks).toEqual([100, 105, 110, 115, 120, 125, 130])
  })

  it('writes decimal steps without rounding noise', () => {
    const { ticks, decimals } = priceScale(0.05, 0.65, 400, 60, 4)
    expect(ticks).toEqual([0.1, 0.2, 0.3, 0.4, 0.5, 0.6])
    expect(decimals).toBe(1)
  })

  it('starts at a plain 0 when the margin reaches below it', () => {
    expect(priceScale(-30, 210, 300, 60, 2).ticks).toEqual([0, 50, 100, 150, 200])
    expect(priceScale(-130, 210, 300, 60, 2).ticks[0]).toBe(0)
  })

  it('never goes finer than the prices of the dataset', () => {
    const { ticks, decimals } = priceScale(99.98, 100.03, 2_000, 60, 2)
    expect(decimals).toBe(2)
    expect(ticks).toEqual([99.98, 99.99, 100, 100.01, 100.02, 100.03])
  })

  it('keeps labels apart over many scales', () => {
    for (let high = 0.001; high < 1e8; high *= 2.3) {
      const { ticks } = priceScale(0, high, 500, 60, 8)
      const step = (ticks[1] ?? 0) - (ticks[0] ?? 0)
      expect((step / high) * 500).toBeGreaterThanOrEqual(60 - 1e-6)
      expect(ticks.length).toBeGreaterThanOrEqual(3)
    }
  })

  it.each([
    ['no height', 0.9, 0.9, 18],
    ['the wrong order', 2, 1, 2],
    ['no numbers', Number.NaN, Number.NaN, 2],
    ['steps too fine for a double at 0.9', 0.9 - 2e-16, 0.9 + 2e-16, 18],
    ['steps too fine for a double at 60,000', 60_000 - 1e-11, 60_000 + 1e-11, 12],
  ])('has no ticks for a range with %s', (_, low, high, priceDecimals) => {
    const { ticks, graduations } = priceScale(low, high, 500, 44, priceDecimals)
    expect(ticks).toEqual([])
    expect(graduations).toEqual([])
  })

  it('keeps every tick apart down to the finest range it accepts', () => {
    for (let margin = 1e-3; margin > 1e-17; margin /= 1.7) {
      const { ticks } = priceScale(0.9 - margin, 0.9 + margin, 500, 44, 18)
      expect(new Set(ticks).size).toBe(ticks.length)
      expect(ticks.length).toBeLessThan(15)
    }
  })
})
