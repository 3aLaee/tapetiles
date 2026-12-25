import type { MarketInfo, Stats } from 'tapetiles'
import { hasUnknownSide } from '../data/select'
import { type Moment, webLink } from '../data/source'
import { formatBytes, formatCount, formatRounded } from '../format'
import type { Picture } from '../render/compositor'
import { formatInterval } from '../time'
import { dotRadius, type FootprintFit } from '../view/crossover'
import type { Interval } from '../view/transform'
import { find, setText } from './dom'
import { describeDetail, type Reading } from './reading'

export interface DetailActions {
  /** Go to a moment, or to the full history for null. */
  visit(moment: Moment | null): void
  toggleFootprint(): void
}

export interface Status {
  readonly view: Interval
  readonly picture: Picture | null
  readonly stats: Readonly<Stats>
  readonly fit: FootprintFit
}

/** All text around the chart: titles, readings, counters, places and credits. */
export class Details {
  readonly #info: MarketInfo
  readonly #actions: DetailActions
  readonly #above = find('above', HTMLElement)
  readonly #range = find('range', HTMLElement)
  readonly #reading = find('reading', HTMLElement)
  readonly #footprint = find('footprint', HTMLButtonElement)
  readonly #unknownKey = find('unknown-key', HTMLElement)
  readonly #dotKey = find('dot-key', HTMLElement)
  readonly #dotSize = find('dot-size', HTMLElement)
  readonly #dotText = find('dot-text', HTMLElement)
  readonly #bytes = find('count-bytes', HTMLElement)
  readonly #requests = find('count-requests', HTMLElement)
  #loading = false
  #rangeText = ''
  #caption = ''
  #footprintOn = false

  constructor(info: MarketInfo, actions: DetailActions) {
    this.#info = info
    this.#actions = actions
    setText(find('symbol', HTMLElement), info.symbol)
    find('synthetic', HTMLElement).hidden = !info.source.synthetic
    find('key', HTMLElement).hidden = false
    find('files', HTMLElement).hidden = false
    setText(find('count-total', HTMLElement), formatBytes(info.bytes))
    this.#footprint.hidden = info.binSize === null
    this.#footprint.addEventListener('click', () => actions.toggleFootprint())
    this.places([])
    showCredit(find('credit', HTMLElement), info.source)
  }

  update({ view, picture, stats, fit }: Status): void {
    setText(this.#bytes, formatBytes(stats.bytes))
    setText(this.#requests, formatCount(stats.requests))
    let detail = ''
    if (picture) {
      detail = describeDetail(picture.candles.step, picture.dots, picture.cells !== null)
      if (this.#footprintOn && fit.kind === 'zoom-in') detail += ' Zoom in to see volume by price.'
      if (this.#footprintOn && fit.kind === 'zoom-out')
        detail += ' Zoom out to see volume by price.'
    }
    this.#rangeText = `${formatInterval(view)} UTC. ${detail}`
    this.#showRange()
    this.#unknownKey.hidden = !picture || !hasUnknownSide(picture.candles, view)
    this.#showDotKey(picture)
  }

  loading(active: boolean): void {
    this.#loading = active
    this.#showRange()
  }

  /** Lists the places to visit, after the full history. */
  places(moments: readonly Moment[]): void {
    const places = [{ title: 'Full history', moment: null }, ...moments.map(toPlace)]
    find('places', HTMLElement).replaceChildren(
      ...places.map(({ title, moment }) => {
        const button = document.createElement('button')
        button.type = 'button'
        button.textContent = title
        button.addEventListener('click', () => this.#actions.visit(moment))
        return button
      }),
    )
  }

  /** Exact values under the pointer, or null to show the caption. */
  reading(reading: Reading | null): void {
    this.#above.classList.toggle('reading', reading !== null || this.#caption !== '')
    this.#reading.classList.toggle('caption', reading === null)
    if (!reading) {
      setText(this.#reading, this.#caption)
      return
    }
    this.#reading.replaceChildren(
      ...reading.flatMap(([name, value]) => {
        const number = document.createElement('b')
        number.textContent = value
        return name ? [`${name} `, number] : [number]
      }),
    )
  }

  /** A sentence about the moment on screen. It gives way to exact values under the pointer. */
  caption(moment: Moment | null): void {
    this.#caption = moment?.note ?? ''
  }

  footprintOn(on: boolean): void {
    this.#footprintOn = on
    this.#footprint.setAttribute('aria-pressed', String(on))
  }

  #showRange(): void {
    setText(
      this.#range,
      this.#loading ? `${this.#rangeText} Loading finer detail.` : this.#rangeText,
    )
  }

  #showDotKey(picture: Picture | null): void {
    const shown = picture?.trades && !picture.cells && picture.dots > 0.5
    const dots = shown && picture.dotReference > 0 ? picture : null
    this.#dotKey.hidden = dots === null
    if (!dots) return
    const size = `${(2 * dotRadius(dots.dotReference, dots.dotReference, dots.dotScale)).toFixed(1)}px`
    if (this.#dotSize.style.width !== size) {
      this.#dotSize.style.width = size
      this.#dotSize.style.height = size
    }
    const base = this.#info.base ? ` ${this.#info.base}` : ''
    setText(this.#dotText, `${formatRounded(dots.dotReference)}${base}`)
  }
}

const toPlace = (moment: Moment): { title: string; moment: Moment } => ({
  title: moment.title,
  moment,
})

function showCredit(line: HTMLElement, source: MarketInfo['source']): void {
  const name = document.createElement(webLink(source.url) ? 'a' : 'span')
  name.textContent = source.name
  if (name instanceof HTMLAnchorElement) {
    name.href = webLink(source.url) as string
    name.rel = 'noopener noreferrer'
  }
  const by = source.attribution ? ` by ${source.attribution}` : ''
  const licence = source.licence ? `, licence ${source.licence}` : ', licence not stated'
  line.replaceChildren('Data: ', name, `${by}${licence}.`)
}
