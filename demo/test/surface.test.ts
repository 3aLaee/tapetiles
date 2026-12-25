import { describe, expect, it } from 'vitest'
import { Surface } from '../src/render/renderer'

/** Like a real canvas, it loses its picture whenever a size is set, even to the same value. */
function fakeCanvas() {
  const size = { width: 300, height: 150 }
  const canvas = {
    cleared: 0,
    getContext: () => ({}),
    get width() {
      return size.width
    },
    set width(value) {
      size.width = value
      canvas.cleared++
    },
    get height() {
      return size.height
    },
    set height(value) {
      size.height = value
      canvas.cleared++
    },
  }
  return canvas
}

describe('Surface', () => {
  it('keeps its picture when the size has not changed', () => {
    const canvas = fakeCanvas()
    const surface = new Surface(canvas as unknown as HTMLCanvasElement)
    surface.resize(800, 60, 1.5)
    expect([canvas.width, canvas.height]).toEqual([1_200, 90])
    canvas.cleared = 0
    surface.resize(800, 60, 1.5)
    expect(canvas.cleared).toBe(0)
  })

  it.each([
    ['width', [801, 60, 1], [801, 60]],
    ['height', [800, 61, 1], [800, 61]],
    ['pixel density', [800, 60, 2], [1_600, 120]],
  ] as const)('follows a new %s', (_, [width, height, ratio], expected) => {
    const canvas = fakeCanvas()
    const surface = new Surface(canvas as unknown as HTMLCanvasElement)
    surface.resize(800, 60, 1)
    surface.resize(width, height, ratio)
    expect([canvas.width, canvas.height]).toEqual(expected)
  })
})
