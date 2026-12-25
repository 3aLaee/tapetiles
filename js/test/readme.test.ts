import { readFileSync } from 'node:fs'
import { stripTypeScriptTypes } from 'node:module'
import { afterAll, afterEach, beforeAll, expect, test } from 'vitest'
import { type Bars, type Market, open, RequestError, type Trades } from '../src/index.js'
import { FixtureServer } from './support/server.js'

type Show = (from: number, to: number, width: number) => Promise<void>

const HOUR = 3_600_000
const START = Date.UTC(2024, 0, 5)

let server: FixtureServer

beforeAll(async () => {
  server = await FixtureServer.start()
})
afterEach(() => server.reset())
afterAll(() => server.stop())

/** Runs the example from the README itself, so that the text cannot drift from what works. */
function showFromReadme(market: Market, draw: (data: Bars | Trades) => void): Show {
  const readme = readFileSync(new URL('../README.md', import.meta.url), 'utf8')
  const blocks = [...readme.matchAll(/```ts\n(.*?)```/gs)].map(([, code]) => code as string)
  const example = blocks.find((code) => code.includes('async function show('))
  if (!example) throw new Error('The README has lost its example')
  return new Function('market', 'draw', `${stripTypeScriptTypes(example)}\nreturn show`)(
    market,
    draw,
  )
}

test('quick pans draw the last view and reject nothing', async () => {
  const market = await open(server.url)
  const drawn: (Bars | Trades)[] = []
  const show = showFromReadme(market, (data) => drawn.push(data))
  server.intercept = async () => {
    await new Promise((resolve) => setTimeout(resolve, 10))
    return false
  }
  const pans: Promise<void>[] = []
  for (let pan = 0; pan < 20; pan++) {
    pans.push(show(START + pan * HOUR, START + (pan + 6) * HOUR, 800))
    await new Promise((resolve) => setTimeout(resolve, 2))
  }
  await expect(Promise.all(pans)).resolves.toHaveLength(20)
  const last = await market.view({ from: START + 19 * HOUR, to: START + 25 * HOUR, width: 800 })
  expect(drawn.at(-1)).toEqual(last)
})

test('a real failure is not hidden', async () => {
  const market = await open(server.url)
  const show = showFromReadme(market, () => {})
  server.intercept = ({ response }) => {
    response.writeHead(404).end()
    return true
  }
  await expect(show(START, START + HOUR, 800)).rejects.toBeInstanceOf(RequestError)
})
