import { type FetchEvent, open } from 'tapetiles'
import { App } from './app'
import { loadMoments, type Moment, manifestUrl } from './data/source'
import { Notice } from './ui/notice'

const SLOW_OPENING = 4_000

async function start(notice: Notice): Promise<void> {
  const requested = new URLSearchParams(location.search).get('data')
  const manifest = manifestUrl(requested, import.meta.env.VITE_DATA_URL, location.href)
  notice.show({ text: 'Opening the dataset.', place: 'centre' })
  const slow = setTimeout(() => {
    const text = `Still waiting for ${manifest.host || 'the server'}. The connection may be slow.`
    notice.show({ text, place: 'centre' })
  }, SLOW_OPENING)

  // Requests can finish before the app exists. They are handed over once it does.
  const early: FetchEvent[] = []
  let app: App | null = null
  const onFetch = (event: FetchEvent): void => {
    if (app) app.onFetch(event)
    else early.push(event)
  }
  const moments = momentsOrNone(manifest)
  const market = await open(manifest.href, { onFetch }).finally(() => clearTimeout(slow))
  app = new App({ market, manifest, notice })
  for (const event of early) app.onFetch(event)
  app.addMoments(await moments)
}

/** The chart works without moments, so a broken file costs only the shortcuts and the opening. */
async function momentsOrNone(manifest: URL): Promise<Moment[]> {
  try {
    return await loadMoments(manifest)
  } catch (error) {
    console.warn('The moments of this dataset could not be used.', error)
    return []
  }
}

function run(notice: Notice): void {
  start(notice).catch((error: unknown) => {
    console.error(error)
    const reason = error instanceof Error ? error.message : String(error)
    const text = navigator.onLine
      ? `The dataset could not be opened. ${reason}`
      : 'You are offline, so the dataset could not be opened.'
    notice.show({ text, place: 'centre', action: { label: 'Try again', run: () => run(notice) } })
  })
}

run(new Notice())
