import { BORDER, labelColumn, NARROW } from './label-column'

/** Where everything sits on the canvas, in CSS pixels. */
export interface Frame {
  readonly left: number
  readonly right: number
  readonly top: number
  /** Bottom of the price area. */
  readonly priceBottom: number
  readonly volumeTop: number
  /** Bottom of the plot, where the time border begins. */
  readonly bottom: number
  /** Font size of the price labels to the right of the plot. */
  readonly labelSize: number
}

const TIME_LABELS = 24

/**
 * Fits the plot between the title block above it, the panel below it and the price labels to its
 * right. `labels` is the width of the longest of them at full size.
 */
export function frameFor(
  width: number,
  height: number,
  above: number,
  below: number,
  labels: number,
): Frame {
  const column = labelColumn(labels, width)
  const left = width < NARROW ? 12 : 24
  const right = Math.max(width - column.width, left + 40)
  const top = above
  const bottom = Math.max(height - below - TIME_LABELS - BORDER, top + 80)
  const volume = Math.min(Math.max((bottom - top) * 0.16, 28), 96)
  const volumeTop = bottom - volume
  const priceBottom = volumeTop - 10
  return { left, right, top, priceBottom, volumeTop, bottom, labelSize: column.size }
}

export const plotWidth = (frame: Frame): number => frame.right - frame.left
