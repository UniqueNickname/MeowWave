// In-memory snapshots belong to the caller's current profile, not a global cache.
export function rememberBounded<K, V>(cache: Map<K, V>, key: K, value: V, limit = 12) {
  cache.delete(key)
  cache.set(key, value)
  for (const oldest of cache.keys()) {
    if (cache.size <= limit) break
    cache.delete(oldest)
  }
}

export function createRequestScope() {
  let generation = 0
  return {
    current: () => generation,
    invalidate: () => ++generation,
    active: (token: number) => token === generation,
  }
}

interface PageBudget {
  active?: () => boolean
  maxPages?: number
  maxMs?: number
  repeatedMessage?: string
}

// The initial cursor may be null or zero. Only a returned null ends the walk.
// The callback owns accumulation and must not publish an incomplete snapshot.
export async function walkPages<C extends string | number | null>(
  initial: C,
  read: (cursor: C) => Promise<C | null>,
  { active = () => true, maxPages = 512, maxMs = 120_000, repeatedMessage = 'Repeated collection cursor' }: PageBudget = {},
) {
  const seen = new Set<C>()
  const started = Date.now()
  let cursor = initial
  function check() {
    if (!active()) throw new Error('Collection request cancelled')
    if (Date.now() - started >= maxMs) throw new Error('Collection time budget exceeded')
  }
  for (let count = 0; count < maxPages; count++) {
    check()
    if (seen.has(cursor)) throw new Error(repeatedMessage)
    seen.add(cursor)
    let timer: ReturnType<typeof setTimeout> | undefined
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new Error('Collection time budget exceeded')), Math.max(0, maxMs - (Date.now() - started)))
    })
    const next = await Promise.race([read(cursor), timeout]).finally(() => clearTimeout(timer))
    check()
    if (next == null) return
    cursor = next
  }
  throw new Error('Collection page budget exceeded')
}

export async function readLocalSnapshot<T>(read: () => Promise<T>, active: () => boolean): Promise<T | undefined> {
  if (!active()) return undefined
  try {
    const value = await read()
    return active() ? value : undefined
  } catch {
    return undefined
  }
}

export function sameSnapshot<T>(previous: T, next: T) {
  return JSON.stringify(previous) === JSON.stringify(next)
}
