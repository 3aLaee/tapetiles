import { expect, test } from 'vitest'
import { RequestQueue, type Ticket } from '../src/queue.js'

/** Runs named tasks that go on until they are finished by hand, and records when they start. */
function setUp() {
  const queue = new RequestQueue()
  const { signal } = new AbortController()
  const started: string[] = []
  const finish = new Map<string, () => void>()
  const add = (name: string, background: boolean): Ticket => {
    const ticket = { background }
    const task = () =>
      new Promise<void>((resolve) => {
        started.push(name)
        finish.set(name, resolve)
      })
    void queue.run(ticket, signal, task)
    return ticket
  }
  const settle = () => new Promise((resolve) => setImmediate(resolve))
  return { queue, started, add, finish: (name: string) => finish.get(name)?.(), settle }
}

test('runs four tasks at once, of which two in the background', async () => {
  const { started, add, finish, settle } = setUp()
  for (const name of ['b1', 'b2', 'b3']) add(name, true)
  await settle()
  expect(started).toEqual(['b1', 'b2'])
  for (const name of ['u1', 'u2', 'u3']) add(name, false)
  await settle()
  expect(started).toEqual(['b1', 'b2', 'u1', 'u2'])

  // An urgent task goes first, although one in the background has waited longer.
  finish('b1')
  await settle()
  expect(started.slice(4)).toEqual(['u3'])
  finish('u1')
  await settle()
  expect(started.slice(5)).toEqual(['b3'])
})

test('a promoted task no longer counts as background work', async () => {
  const { queue, started, add, settle } = setUp()
  const [first] = ['b1', 'b2', 'b3', 'b4'].map((name) => add(name, true))
  const last = add('b5', true)
  await settle()
  queue.promote(last)
  await settle()
  expect(started).toEqual(['b1', 'b2', 'b5'])
  queue.promote(first as Ticket)
  await settle()
  expect(started).toEqual(['b1', 'b2', 'b5', 'b3'])
})
