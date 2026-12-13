import type { ComponentPublicInstance, Ref } from 'vue'
import { computed, ref, watch } from 'vue'

export function createArtworkQueue(limit = 6) {
  let active = 0
  const pending: (() => void)[] = []
  function pump() {
    for (let capacity = limit - active; capacity > 0 && pending.length; capacity = limit - active) {
      pending.shift()!()
    }
  }
  return (load: () => Promise<string | null>, relevant: () => boolean): Promise<string | null> => new Promise(resolve => {
    pending.push(() => {
      if (!relevant()) {
        resolve(null)
        return
      }
      active++
      void Promise.resolve().then(load).catch(() => null).then(resolve).finally(() => {
        active--
        pump()
      })
    })
    pump()
  })
}

export const queueRowArtwork = createArtworkQueue()

const callbacks = new Map<Element, (visible: boolean) => void>()
let observer: IntersectionObserver | undefined

export function useRowVisibility(row: Ref<HTMLElement | ComponentPublicInstance | null>) {
  const visible = ref(typeof IntersectionObserver === 'undefined')
  const element = computed(() => {
    const target = row.value instanceof HTMLElement ? row.value : row.value?.$el
    return target instanceof HTMLElement ? target : undefined
  })
  watch(element, (target, _, onCleanup) => {
    if (!target || typeof IntersectionObserver === 'undefined') return
    visible.value = false
    observer ??= new IntersectionObserver(entries => {
      for (const entry of entries) callbacks.get(entry.target)?.(entry.isIntersecting)
    }, { rootMargin: '160px 0px' })
    callbacks.set(target, value => { visible.value = value })
    observer.observe(target)
    onCleanup(() => {
      callbacks.delete(target)
      observer?.unobserve(target)
      if (!callbacks.size) {
        observer?.disconnect()
        observer = undefined
      }
    })
  }, { flush: 'post', immediate: true })
  return visible
}

// Weak ownership ties cover memory to the current workspace, not a global
// account cache. A profile change invalidates all previously retained images.
interface Cache { profile: string; entries: Map<string, string>; size: number }
const caches = new WeakMap<object, Cache>()
export function rowArtworkCache(owner: object, profile: string) {
  let cache = caches.get(owner)
  if (!cache || cache.profile !== profile) {
    cache = { profile, entries: new Map(), size: 0 }
    caches.set(owner, cache)
  }
  const current = cache
  return {
    get: (key: string) => current.entries.get(key),
    set(key: string, value: string) {
      if (caches.get(owner) !== current || value.length > 700_000) return
      current.size -= current.entries.get(key)?.length ?? 0
      current.entries.delete(key)
      current.entries.set(key, value)
      current.size += value.length
      while (current.size > 24_000_000 || current.entries.size > 300) {
        const first = current.entries.keys().next().value!
        current.size -= current.entries.get(first)!.length
        current.entries.delete(first)
      }
    },
  }
}
