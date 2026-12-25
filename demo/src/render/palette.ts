/** Canvas colours, read from the style sheet so both themes are defined in one place. */
export interface Palette {
  readonly paper: string
  readonly ink: string
  readonly inkSoft: string
  readonly line: string
  /** Parts of files that have not been downloaded. */
  readonly tile: string
  readonly buy: string
  readonly sell: string
  readonly unknown: string
  /** Notes printed over the chart, such as declared gaps. */
  readonly note: string
  readonly family: string
}

export function readPalette(element: Element): Palette {
  const style = getComputedStyle(element)
  const token = (name: string): string => style.getPropertyValue(`--${name}`).trim()
  return {
    paper: token('paper'),
    ink: token('ink'),
    inkSoft: token('ink-soft'),
    line: token('line'),
    tile: token('tile'),
    buy: token('buy'),
    sell: token('sell'),
    unknown: token('unknown'),
    note: token('note'),
    family: token('type'),
  }
}
