/** Thickness of the graduated border along the time and price axes. */
export const BORDER = 5
/** Space between the border and a price label. */
export const LABEL_GAP = 8
export const LABEL_SIZE = 12
const SMALLEST_LABEL = 9
const AROUND_LABEL = BORDER + LABEL_GAP + 2

export const NARROW = 640
const NARROW_COLUMN = 62
const WIDE_COLUMN = 88

export interface LabelColumn {
  readonly width: number
  /** Font size of the price labels. */
  readonly size: number
}

/**
 * The column for price labels, the longest of which is `text` pixels wide at full size. Every
 * digit has to be visible, because a price that is cut off reads as another price. So the
 * column gets wider, and where that would take over a third of the screen the font gets smaller.
 */
export function labelColumn(text: number, screen: number): LabelColumn {
  const fitting = (LABEL_SIZE * (Math.floor(screen / 3) - AROUND_LABEL)) / text
  const size = Math.min(Math.max(fitting, SMALLEST_LABEL), LABEL_SIZE)
  const needed = Math.ceil((text * size) / LABEL_SIZE) + AROUND_LABEL
  return { width: Math.max(screen < NARROW ? NARROW_COLUMN : WIDE_COLUMN, needed), size }
}

/** The room kept for labels from one frame to the next. */
export interface LabelRoom {
  /** Width of the longest label at full size. */
  readonly text: number
  /** Length of the view when the room was last fitted to the labels. */
  readonly span: number
}

export const NO_LABELS: LabelRoom = { text: 0, span: 0 }

/** Panning changes the length of a view by rounding errors only. */
const SAME_ZOOM = 0.001

/**
 * Grows at once and shrinks only when the chart has come to rest after a zoom. Prices are
 * rescaled all the time during a pan, and the chart must not shake with them. Shrinking once per
 * zoom also means that the width of the plot and the labels cannot keep changing each other.
 */
export function fitLabels(
  last: LabelRoom,
  text: number,
  span: number,
  resting: boolean,
): LabelRoom {
  const zoomed = Math.abs(span - last.span) > last.span * SAME_ZOOM
  if (resting && zoomed) return { text, span }
  return text > last.text ? { text, span: last.span } : last
}
