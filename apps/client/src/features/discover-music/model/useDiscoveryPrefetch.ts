import type { DiscoveryTrack } from '../../../shared/platform'
import { nextTick, onScopeDispose, watch } from 'vue'
import { prefetchDiscoveryTrack } from './prefetchDiscoveryTrack'

const idleMs = 2500
const maxTracks = 3

// Keep one speculative job at a time even across rapidly changing pages.
let running = false

export function useDiscoveryPrefetch(
  root: () => HTMLElement | undefined,
  tracks: () => DiscoveryTrack[],
  enabled: () => boolean,
  page: () => string,
) {
  let observer: IntersectionObserver | undefined
  let timer: ReturnType<typeof setTimeout> | undefined
  let generation = 0
  let visible = new Set<string>()
  let attempted = new Set<string>()

  function clearTimer() {
    if (timer !== undefined) clearTimeout(timer)
    timer = undefined
  }

  function cancel() {
    generation++
    clearTimer()
  }

  function schedule() {
    clearTimer()
    if (!enabled() || document.visibilityState === 'hidden' || attempted.size >= maxTracks) return
    const track = tracks().find(item => visible.has(item.id) && !attempted.has(item.id))
    if (!track) return
    const request = generation
    timer = setTimeout(async () => {
      timer = undefined
      if (request !== generation || !enabled() || !visible.has(track.id) || document.visibilityState === 'hidden') return
      if (running) {
        schedule()
        return
      }
      attempted.add(track.id)
      running = true
      try {
        await prefetchDiscoveryTrack(track, () => request === generation && enabled() && visible.has(track.id) && document.visibilityState !== 'hidden')
      } finally {
        running = false
        if (request === generation) schedule()
      }
    }, idleMs)
  }

  watch(page, () => {
    cancel()
    attempted = new Set()
    visible = new Set()
  }, { flush: 'sync' })

  watch([tracks, root], async () => {
    cancel()
    observer?.disconnect()
    visible = new Set()
    const request = generation
    await nextTick()
    if (request !== generation || typeof IntersectionObserver === 'undefined' || !root()) return
    const instance = new IntersectionObserver((entries, source) => {
      if (observer !== source) return
      for (const entry of entries) {
        const id = (entry.target as HTMLElement).dataset.discoveryTrack
        if (!id) continue
        if (entry.isIntersecting && entry.intersectionRatio >= 0.25) visible.add(id)
        else visible.delete(id)
      }
      schedule()
    }, { threshold: 0.25 })
    observer = instance
    for (const element of root()?.querySelectorAll('[data-discovery-track]') ?? []) instance.observe(element)
  }, { immediate: true, flush: 'post' })

  watch(enabled, (active) => {
    if (!active) cancel()
    else schedule()
  }, { flush: 'sync' })

  function visibilityChanged() {
    if (document.visibilityState === 'hidden') cancel()
    else schedule()
  }
  document.addEventListener('visibilitychange', visibilityChanged)
  onScopeDispose(() => {
    cancel()
    observer?.disconnect()
    document.removeEventListener('visibilitychange', visibilityChanged)
  })
}
