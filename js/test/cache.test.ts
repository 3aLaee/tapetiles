import { expect, test } from 'vitest'
import { Cache } from '../src/cache.js'

/** A cache with room for two of its three values, none of them in use. */
function filled(...keys: string[]): Cache {
  const cache = new Cache(20)
  for (const key of keys) {
    cache.add(key, key, 10)
    cache.unpin(key)
  }
  return cache
}

test('drops the value that was not used for the longest time', () => {
  expect(filled('a', 'b', 'c').get('a')).toBeUndefined()

  const cache = filled('a', 'b')
  expect(cache.get('a')).toBe('a')
  cache.add('c', 'c', 10)
  expect(cache.get('b')).toBeUndefined()
  expect(cache.get('a')).toBe('a')
  expect(cache.bytes).toBe(20)
})

test('keeps values in use, even over its limit, until they are let go', () => {
  const cache = filled('a', 'b')
  cache.pin('a')
  cache.pin('a')
  cache.add('c', 'c', 10)
  cache.add('d', 'd', 10)
  expect(cache.bytes).toBe(30)
  cache.unpin('a')
  expect(cache.get('a')).toBe('a')
  cache.unpin('a')
  expect(cache.get('a')).toBeUndefined()
  expect(cache.bytes).toBe(20)
})
