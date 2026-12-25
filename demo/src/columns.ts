/**
 * Reads a column at an index the caller has already bounded. The type checker cannot know
 * that, and a check per element would cost time in the drawing loops.
 */
export function at(column: ArrayLike<number>, index: number): number {
  return column[index] as number
}

/** Index of the first value that is at least `value` in a column that never decreases. */
export function lowerBound(column: ArrayLike<number>, value: number): number {
  let low = 0
  let high = column.length
  while (low < high) {
    const middle = (low + high) >>> 1
    if (at(column, middle) < value) low = middle + 1
    else high = middle
  }
  return low
}
