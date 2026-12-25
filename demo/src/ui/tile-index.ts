import type { FetchEvent, MarketInfo } from 'tapetiles'
import { ByteRanges } from '../data/byte-ranges'
import type { Palette } from '../render/palette'
import { Surface } from '../render/renderer'

export interface FileRow {
  readonly label: string
  readonly files: readonly { readonly path: string; readonly bytes: number }[]
}

/**
 * Groups files by level of detail: long bars first, then short ones, single trades and volume
 * by price. Files keep the manifest's time order within a row.
 */
export function fileRows(info: Pick<MarketInfo, 'files' | 'timeframes'>): FileRow[] {
  const folders = new Map<string, { path: string; bytes: number }[]>()
  for (const file of info.files) {
    const folder = file.path.slice(0, Math.max(file.path.lastIndexOf('/'), 0))
    folders.set(folder, [...(folders.get(folder) ?? []), file])
  }
  const order = [...info.timeframes].reverse().map((name) => `bars/${name}`)
  const rank = (folder: string): number => {
    const found = order.indexOf(folder)
    if (found >= 0) return found
    return folder === 'trades' ? order.length : order.length + 1
  }
  const label = (folder: string): string => {
    if (folder.startsWith('bars/')) return folder.slice('bars/'.length)
    return folder.startsWith('bins') ? 'by price' : folder
  }
  return [...folders]
    .sort(([a], [b]) => rank(a) - rank(b))
    .map(([folder, files]) => ({ label: label(folder), files }))
}

const GLOW_TIME = 1_100
const LABEL_WIDTH = 48
const ROW_GAP = 2
/** Room for the first and last label, which are taller than their rows. */
const EDGE = 4

/**
 * Shows which bytes of which files have been downloaded, one row per level of detail. Each
 * row is scaled to its own size, so small files stay visible next to large ones.
 */
export class TileIndex {
  readonly #surface: Surface
  readonly #canvas: HTMLCanvasElement
  readonly #rows: FileRow[]
  readonly #loaded = new Map<string, ByteRanges>()
  #fresh: { event: FetchEvent; at: number }[] = []

  constructor(canvas: HTMLCanvasElement, info: MarketInfo) {
    this.#canvas = canvas
    this.#surface = new Surface(canvas)
    this.#rows = fileRows(info)
    for (const file of info.files) this.#loaded.set(file.path, new ByteRanges())
  }

  resize(ratio: number): void {
    const { clientWidth, clientHeight } = this.#canvas
    this.#surface.resize(clientWidth, clientHeight, ratio)
  }

  add(event: FetchEvent, now: number): void {
    this.#loaded.get(event.path)?.add(event.start, event.end)
    this.#fresh.push({ event, at: now })
    const touched = [...this.#loaded.values()].filter((ranges) => ranges.bytes > 0).length
    const label = `Files in this dataset: parts of ${touched} of ${this.#loaded.size} downloaded`
    this.#canvas.setAttribute('aria-label', label)
  }

  /** Draws the strip. Returns whether newly arrived parts are still settling. */
  draw(palette: Palette, now: number, still: boolean): boolean {
    this.#fresh = still ? [] : this.#fresh.filter(({ at }) => now - at < GLOW_TIME)
    const { ctx, width, height, ratio } = this.#surface
    this.#surface.clear()
    const pitch = (height - 2 * EDGE) / this.#rows.length
    const thickness = Math.max(Math.floor(pitch) - ROW_GAP, 3)
    const left = LABEL_WIDTH
    const room = width - 2 * LABEL_WIDTH
    if (room <= 0) return false
    ctx.font = `400 11px ${palette.family}`
    ctx.textBaseline = 'middle'

    this.#rows.forEach((row, index) => {
      const top = Math.round((EDGE + index * pitch) * ratio) / ratio
      ctx.fillStyle = palette.inkSoft
      // Rows are closer together than lines of text, so labels take turns on either side.
      ctx.textAlign = index % 2 === 0 ? 'right' : 'left'
      ctx.fillText(row.label, index % 2 === 0 ? left - 8 : left + room + 8, top + thickness / 2)

      const total = row.files.reduce((sum, file) => sum + file.bytes, 0)
      const gap = room / row.files.length > 5 ? 2 : 0
      let offset = 0
      for (const file of row.files) {
        const x = left + (offset / total) * room
        const span = Math.max((file.bytes / total) * room - gap, 0.5)
        offset += file.bytes
        ctx.fillStyle = palette.tile
        ctx.fillRect(x, top, span, thickness)
        const paint = (start: number, end: number): void => {
          const from = (start / file.bytes) * span
          ctx.fillRect(x + from, top, Math.max(((end - start) / file.bytes) * span, 1), thickness)
        }
        ctx.fillStyle = palette.ink
        for (const [start, end] of this.#loaded.get(file.path)?.ranges ?? []) paint(start, end)
        ctx.fillStyle = palette.note
        for (const { event, at } of this.#fresh) {
          if (event.path !== file.path) continue
          ctx.globalAlpha = 1 - (now - at) / GLOW_TIME
          paint(event.start, event.end)
        }
        ctx.globalAlpha = 1
      }
    })
    return this.#fresh.length > 0
  }
}
