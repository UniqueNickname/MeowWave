export interface CollectionWeight {
  items: number
  bytes: number
}

export interface CollectionCacheBudget extends CollectionWeight {
  entries: number
}

const standardBudget: CollectionCacheBudget = { entries: 12, items: 6000, bytes: 12 * 1024 * 1024 }

/** Approximate retained JS data without allocating a serialized snapshot. */
export function collectionWeight(value: unknown, items: number): CollectionWeight {
  let bytes = items * 96
  const pending = [value]
  while (pending.length && bytes <= standardBudget.bytes) {
    const next = pending.pop()
    if (typeof next === 'string') {
      bytes += 16 + next.length * 2
    } else if (Array.isArray(next)) {
      bytes += 32 + next.length * 8
      if (bytes <= standardBudget.bytes) for (const item of next) pending.push(item)
    } else if (next && typeof next === 'object') {
      bytes += 48
      for (const [key, item] of Object.entries(next)) {
        bytes += 24 + key.length * 2
        if (bytes > standardBudget.bytes) break
        pending.push(item)
      }
    } else {
      bytes += 8
    }
  }
  return { items, bytes }
}

export class CollectionCache<K, V> {
  private readonly entries = new Map<K, { value: V; weight: CollectionWeight }>()
  private readonly budget: CollectionCacheBudget
  private readonly weigh: (value: V) => CollectionWeight
  private items = 0
  private bytes = 0

  constructor(weigh: (value: V) => CollectionWeight, budget: CollectionCacheBudget = standardBudget) {
    this.weigh = weigh
    this.budget = budget
  }

  get(key: K): V | undefined {
    const entry = this.entries.get(key)
    if (!entry) return undefined
    this.entries.delete(key)
    this.entries.set(key, entry)
    return entry.value
  }

  set(key: K, value: V): boolean {
    const weight = this.weigh(value)
    this.delete(key)
    if (!Number.isSafeInteger(weight.items) || !Number.isSafeInteger(weight.bytes)
      || weight.items < 0 || weight.bytes < 0
      || weight.items > this.budget.items || weight.bytes > this.budget.bytes || this.budget.entries < 1) return false
    this.entries.set(key, { value, weight })
    this.items += weight.items
    this.bytes += weight.bytes
    for (const oldest of this.entries.keys()) {
      if (this.entries.size <= this.budget.entries && this.items <= this.budget.items && this.bytes <= this.budget.bytes) break
      this.delete(oldest)
    }
    return true
  }

  delete(key: K): boolean {
    const entry = this.entries.get(key)
    if (!entry) return false
    this.items -= entry.weight.items
    this.bytes -= entry.weight.bytes
    return this.entries.delete(key)
  }

  clear() {
    this.entries.clear()
    this.items = 0
    this.bytes = 0
  }

  usage(): CollectionCacheBudget {
    return { entries: this.entries.size, items: this.items, bytes: this.bytes }
  }
}
