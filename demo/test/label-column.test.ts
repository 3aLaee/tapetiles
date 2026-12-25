import { describe, expect, it } from 'vitest'
import { formatCrosshairPrice } from '../src/format'
import { frameFor, plotWidth } from '../src/render/frame'
import {
  BORDER,
  fitLabels,
  type LabelRoom,
  labelColumn,
  NO_LABELS,
} from '../src/render/label-column'

const HOUR = 3_600_000
/** Space between the border and a label. */
const GAP = 8

describe('label column', () => {
  it.each([
    [375, 62],
    [639, 62],
    [640, 88],
    [1_200, 88],
  ])('stays as narrow as before for short labels on %d pixels', (screen, column) => {
    for (const text of [0, 18, 40, 47]) {
      expect(labelColumn(text, screen)).toEqual({ width: column, size: 12 })
      expect(frameFor(screen, 800, 150, 200, text).right).toBe(screen - column)
    }
  })

  it('holds the whole of every label, on every screen', () => {
    for (const screen of [320, 375, 480, 639, 640, 1_200, 3_840]) {
      for (let text = 1; text < 160; text += 0.7) {
        const { right, labelSize } = frameFor(screen, 800, 150, 200, text)
        expect(right + BORDER + GAP + (text * labelSize) / 12).toBeLessThan(screen)
      }
    }
  })

  it('takes a third of a narrow screen at most while the labels can still be read', () => {
    // Twenty digits, such as 0.000000000012345678, are about 120 pixels at full size.
    const { width, size } = labelColumn(120, 375)
    expect(width).toBeLessThanOrEqual(375 / 3)
    expect(size).toBeLessThan(12)
    expect(size).toBeGreaterThanOrEqual(9)
    expect(labelColumn(120, 1_200).size).toBe(12)
  })

  it('goes over a third rather than below nine pixels or cutting a digit', () => {
    const { width, size } = labelColumn(200, 375)
    expect(size).toBe(9)
    expect(width).toBeGreaterThan(150 + BORDER + GAP)
  })
})

describe('room for labels from frame to frame', () => {
  const fitted: LabelRoom = { text: 60, span: HOUR }

  it('grows at once, whatever the chart is doing', () => {
    expect(fitLabels(fitted, 66, HOUR, false).text).toBe(66)
    expect(fitLabels(fitted, 66, HOUR, true).text).toBe(66)
    expect(fitLabels(fitted, 66, 2 * HOUR, false).text).toBe(66)
  })

  it('never shrinks during a pan, however often the labels change', () => {
    let room = fitted
    const widths = [60, 54, 66, 54, 60, 48, 66, 60].map((text, frame) => {
      // Moving the view changes its length by a rounding error.
      room = fitLabels(room, text, HOUR + (frame % 2) * 2 ** -12, frame % 3 === 0)
      return room.text
    })
    expect(widths).toEqual([60, 60, 66, 66, 66, 66, 66, 66])
  })

  it('shrinks once when the chart comes to rest after a zoom', () => {
    const zooming = fitLabels(fitted, 30, 5 * HOUR, false)
    expect(zooming.text).toBe(60)
    const rested = fitLabels(zooming, 30, 5 * HOUR, true)
    expect(rested.text).toBe(30)
    expect(fitLabels(rested, 24, 5 * HOUR, true).text).toBe(30)
  })

  it('comes to rest even if every width of the plot asks for other labels', () => {
    let room = NO_LABELS
    let changes = 0
    for (let frame = 0; frame < 100; frame++) {
      const plot = plotWidth(frameFor(1_200, 800, 150, 200, room.text))
      // The worst case: a wide plot wants long labels and a narrow plot wants short ones.
      const next = fitLabels(room, plot > 1_080 ? 100 : 40, HOUR, true)
      if (next.text !== room.text) changes++
      room = next
    }
    expect(changes).toBe(1)
  })
})

describe('price at the crosshair', () => {
  const anything = (): boolean => true
  const nothing = (): boolean => false

  it('has every digit of the dataset where they fit', () => {
    expect(formatCrosshairPrice(2_312.456, { all: 2, axis: 0 }, anything)).toBe('2,312.46')
    expect(formatCrosshairPrice(0.0512345, { all: 5, axis: 3 }, anything)).toBe('0.05123')
  })

  it('keeps every digit when there are hardly more than on the axis', () => {
    expect(formatCrosshairPrice(60_000.017, { all: 2, axis: 0 }, nothing)).toBe('60,000.02')
    expect(formatCrosshairPrice(0.90000001, { all: 8, axis: 8 }, nothing)).toBe('0.90000001')
  })

  it('says so when it leaves digits out', () => {
    const price = 0.900123456789
    expect(formatCrosshairPrice(price, { all: 18, axis: 4 }, nothing)).toBe('\u22480.900123')
    expect(formatCrosshairPrice(2_312.456, { all: 8, axis: 0 }, nothing)).toBe('\u22482,312.46')
  })
})
