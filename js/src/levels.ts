/**
 * Picks the finest step that splits a span into at most `maxBars`, or the coarsest one when
 * even that gives more.
 *
 * @param steps bar lengths, finest first, in the same unit as `span`.
 * @returns position in `steps`.
 */
export function pickLevel(steps: number[], span: number, maxBars: number): number {
  const index = steps.findIndex((step) => span / step <= maxBars)
  return index < 0 ? steps.length - 1 : index
}
