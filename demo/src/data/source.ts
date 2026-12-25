import { type Interval, spanOf } from '../view/transform'

/**
 * Picks the manifest to open. `requested` comes from the address bar, so it is limited to the
 * page's own origin or a complete http(s) address. A form such as `//host/x` is refused
 * because it reads like a path while pointing at another site.
 */
export function manifestUrl(requested: string | null, fallback: string, page: string): URL {
  if (requested === null || requested.trim() === '') return new URL(fallback, page)
  let url: URL
  try {
    url = new URL(requested, page)
  } catch {
    throw new Error(`"${shorten(requested)}" is not a valid dataset address.`)
  }
  const complete = /^https?:\/\//i.test(requested.trim())
  if (url.origin !== new URL(page).origin && !complete) {
    throw new Error('A dataset on another site needs a full address starting with https://.')
  }
  if (url.protocol !== 'https:' && url.protocol !== 'http:') {
    throw new Error('A dataset address has to start with https:// or http://.')
  }
  if (url.username || url.password) {
    throw new Error('A dataset address cannot contain a user name or password.')
  }
  return url
}

/** A link from a dataset, or null when it is anything but a full `https:` address. */
export function webLink(address: string | null): string | null {
  if (address === null || !URL.canParse(address)) return null
  const url = new URL(address)
  return url.protocol === 'https:' ? url.href : null
}

/** A place worth visiting in a dataset. */
export interface Moment {
  readonly title: string
  readonly note: string
  readonly view: Interval
  /** A closer look inside `view`, visited next by the opening. */
  readonly closeup: Interval | null
}

const MOST_MOMENTS = 8

/**
 * Reads `moments.json`, which sits next to a manifest and may come from anyone. The first
 * moment is the one the opening flies to.
 */
export function parseMoments(input: unknown): Moment[] {
  const list = field(input, 'moments')
  if (!Array.isArray(list)) throw new Error('moments.json has no "moments" list.')
  return list.slice(0, MOST_MOMENTS).map((item, index) => {
    const where = `moments[${index}]`
    const closeup = field(item, 'closeup')
    return {
      title: text(item, 'title', 40, where),
      note: text(item, 'note', 240, where),
      view: interval(item, where),
      closeup: closeup === undefined ? null : interval(closeup, `${where}.closeup`),
    }
  })
}

/** Loads the moments of a dataset. A dataset without the file has none. */
export async function loadMoments(manifest: URL): Promise<Moment[]> {
  const response = await fetch(new URL('moments.json', manifest))
  if (response.status === 404) return []
  if (!response.ok) throw new Error(`moments.json: the server answered ${response.status}.`)
  return parseMoments(await response.json())
}

function field(value: unknown, name: string): unknown {
  return typeof value === 'object' && value !== null
    ? (value as Record<string, unknown>)[name]
    : undefined
}

function text(value: unknown, name: string, most: number, where: string): string {
  const found = field(value, name)
  if (typeof found !== 'string' || found.length === 0 || found.length > most) {
    throw new Error(`${where}.${name} must be text of 1 to ${most} characters.`)
  }
  return found
}

function interval(value: unknown, where: string): Interval {
  const [from, to] = ['from', 'to'].map((name) => {
    const found = field(value, name)
    return typeof found === 'string' ? Date.parse(found) : Number.NaN
  }) as [number, number]
  const view = { from, to }
  if (!(spanOf(view) > 0)) throw new Error(`${where} needs "from" before "to", as ISO 8601 times.`)
  return view
}

const shorten = (value: string): string => (value.length > 80 ? `${value.slice(0, 80)}...` : value)
