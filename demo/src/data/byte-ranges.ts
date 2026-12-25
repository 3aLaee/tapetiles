/** Which bytes of one file have been downloaded, as sorted ranges that never touch. */
export class ByteRanges {
  #ranges: [start: number, end: number][] = []

  get ranges(): readonly (readonly [start: number, end: number])[] {
    return this.#ranges
  }

  add(start: number, end: number): void {
    if (!(end > start)) return
    const before = this.#ranges.filter((range) => range[1] < start)
    const after = this.#ranges.filter((range) => range[0] > end)
    const touched = this.#ranges.slice(before.length, this.#ranges.length - after.length)
    const merged: [number, number] = [
      Math.min(start, ...touched.map((range) => range[0])),
      Math.max(end, ...touched.map((range) => range[1])),
    ]
    this.#ranges = [...before, merged, ...after]
  }

  get bytes(): number {
    return this.#ranges.reduce((sum, [start, end]) => sum + end - start, 0)
  }
}
