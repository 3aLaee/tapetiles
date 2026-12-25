interface Entry {
  value: unknown
  bytes: number
  /** Readers that are using the value right now. */
  pins: number
}

/**
 * Keeps the most recently used values within a number of bytes.
 *
 * Pinned values are never evicted, so the total can pass the limit while one read needs
 * more than fits. It shrinks again as soon as the pins are gone.
 */
export class Cache {
  /** Oldest use first, because a `Map` keeps insertion order. */
  private readonly entries = new Map<string, Entry>()
  private total = 0

  constructor(private readonly limit: number) {}

  get bytes(): number {
    return this.total
  }

  get<T>(key: string): T | undefined {
    return this.touch(key)?.value as T | undefined
  }

  /** Like `get`, and protects the value until a matching `unpin`. */
  pin<T>(key: string): T | undefined {
    const entry = this.touch(key)
    if (entry) entry.pins++
    return entry?.value as T | undefined
  }

  unpin(key: string): void {
    const entry = this.entries.get(key)
    if (!entry) return
    entry.pins--
    this.evict()
  }

  /** Stores a value with one pin. Both users of a value stored twice may still unpin it. */
  add(key: string, value: unknown, bytes: number): void {
    const pins = (this.entries.get(key)?.pins ?? 0) + 1
    this.remove(key)
    this.entries.set(key, { value, bytes, pins })
    this.total += bytes
    this.evict()
  }

  clear(): void {
    this.entries.clear()
    this.total = 0
  }

  private touch(key: string): Entry | undefined {
    const entry = this.entries.get(key)
    if (entry) {
      this.entries.delete(key)
      this.entries.set(key, entry)
    }
    return entry
  }

  private evict(): void {
    for (const [key, entry] of this.entries) {
      if (this.total <= this.limit) return
      if (entry.pins === 0) this.remove(key)
    }
  }

  private remove(key: string): void {
    this.total -= this.entries.get(key)?.bytes ?? 0
    this.entries.delete(key)
  }
}
