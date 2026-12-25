import { expect, test } from 'vitest'
import { toMillis, toRange } from '../src/time.js'

/** Up to 2248, a number of milliseconds has room for every single microsecond. */
const EXACT_MICROS = 2 ** 43 * 1000

test('every stored time survives the way to milliseconds and back', () => {
  let state = 7
  const random = () => {
    state = (Math.imul(state, 1_664_525) + 1_013_904_223) >>> 0
    return state / 2 ** 32
  }
  const wrong: number[] = []
  for (let round = 0; round < 200_000; round++) {
    const micros = Math.floor((random() + random() / 2 ** 32) * (EXACT_MICROS - 1))
    const range = toRange({ from: toMillis(micros), to: toMillis(micros + 1) })
    if (range.from !== micros || range.to !== micros + 1) wrong.push(micros)
  }
  expect(wrong).toEqual([])
})

test('times outside the layout move to its limits', () => {
  expect(toRange({ from: -5, to: 1e300 })).toEqual({ from: 0, to: Number.MAX_SAFE_INTEGER })
})
