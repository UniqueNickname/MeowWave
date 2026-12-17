import { cancelledRead, CollectionReadError, withReadSignal } from './reads'

export { CollectionCache, collectionWeight } from './cache'
export { collectionReadKey, collectionReads, createCollectionReadPool, isCollectionLimit } from './reads'

export function createRequestScope() {
  let generation = 0
  let controller = new AbortController()
  return {
    current: () => generation,
    invalidate() {
      controller.abort(cancelledRead())
      controller = new AbortController()
      return ++generation
    },
    active: (token: number) => token === generation,
    signal: (token: number) => token === generation ? controller.signal : AbortSignal.abort(cancelledRead()),
  }
}

// Action budgets are deliberately larger than navigation cache budgets.
export const COLLECTION_ACTION_ITEMS = 50_000
export function enforceCollectionSize(items: number, limit = COLLECTION_ACTION_ITEMS) {
  if (items > limit) throw new CollectionReadError('limit', 'Collection item budget exceeded')
}

interface PageBudget {
  active?: () => boolean
  signal?: AbortSignal
  maxPages?: number
  maxMs?: number
  repeatedMessage?: string
}

// The initial cursor may be null or zero. Only a returned null ends the walk.
export async function walkPages<C extends string | number | null>(
  initial: C,
  read: (cursor: C, signal: AbortSignal) => Promise<C | null>,
  { active = () => true, signal, maxPages = 512, maxMs = 120_000, repeatedMessage = 'Repeated collection cursor' }: PageBudget = {},
) {
  if (maxMs <= 0) throw new CollectionReadError('timeout', 'Collection time budget exceeded')
  const seen = new Set<C>()
  const controller = new AbortController()
  const abort = () => controller.abort(signal?.reason ?? cancelledRead())
  if (signal?.aborted) abort()
  else signal?.addEventListener('abort', abort, { once: true })
  const timer = setTimeout(() => controller.abort(new CollectionReadError('timeout', 'Collection time budget exceeded')), maxMs)
  let cursor = initial
  try {
    for (let count = 0; count < maxPages; count++) {
      controller.signal.throwIfAborted()
      if (!active()) throw cancelledRead()
      if (seen.has(cursor)) throw new Error(repeatedMessage)
      seen.add(cursor)
      const next = await withReadSignal(read(cursor, controller.signal), controller.signal)
      if (!active()) throw cancelledRead()
      if (next == null) return
      cursor = next
    }
    throw new CollectionReadError('limit', 'Collection page budget exceeded')
  } finally {
    clearTimeout(timer)
    signal?.removeEventListener('abort', abort)
    controller.abort(cancelledRead())
  }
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
  if (Array.isArray(previous) && Array.isArray(next)) {
    return previous.length === next.length && previous.every((item, index) => JSON.stringify(item) === JSON.stringify(next[index]))
  }
  return JSON.stringify(previous) === JSON.stringify(next)
}
