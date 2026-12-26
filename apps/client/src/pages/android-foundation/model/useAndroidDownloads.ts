import type { AndroidDownloadControl, AndroidDownloadSnapshot } from '../../../shared/platform'
import { onMounted, onUnmounted, ref } from 'vue'
import { androidDownloads } from '../../../shared/platform'

const codes: Record<string, string> = {
  DOWNLOAD_NO_SPACE: 'androidDownloads.noSpace',
  DOWNLOAD_HASH_OR_FORMAT: 'androidDownloads.invalidFile',
  DOWNLOAD_IN_USE: 'androidDownloads.inUse',
  STORAGE_ACQUISITION_FAILED: 'androidSources.acquisitionFailed',
  STORAGE_UNAVAILABLE: 'androidDownloads.storageOffline',
  STORAGE_AUDIO_CHANGED: 'androidDownloads.changed',
  AUDIO_LOCAL_MISSING: 'androidDownloads.missing',
  AUTH_SESSION_EXPIRED: 'authExpired',
}

export function downloadError(code: unknown) {
  const value = typeof code === 'string' ? code : code instanceof Error ? code.message : ''
  return codes[value] ?? 'androidDownloads.failed'
}

export function useAndroidDownloads() {
  const snapshot = ref<AndroidDownloadSnapshot>()
  const error = ref('')
  const busy = ref(false)
  const moreBusy = ref(false)
  let timer: ReturnType<typeof setTimeout> | undefined
  let alive = true
  let reading = false
  let generation = 0
  let limit = 30

  function schedule() {
    clearTimeout(timer)
    if (alive && !document.hidden) timer = setTimeout(() => { void refresh() }, 3000)
  }
  async function refresh() {
    if (!alive || document.hidden || reading || busy.value || moreBusy.value) {
      schedule()
      return
    }
    const requested = generation
    reading = true
    try {
      // Preserve pages the listener has already loaded while refreshing their
      // genuine native queue state; never drive the WorkManager from polling.
      const current = await androidDownloads.read(0, Math.min(100, limit))
      let cursor = current.next_offset
      const known = new Set(current.items.map(row => row.recording_id))
      while (cursor !== null && current.items.length < limit) {
        if (!alive || generation !== requested) break
        const page = await androidDownloads.read(cursor, Math.min(100, limit - current.items.length))
        current.items.push(...page.items.filter(row => {
          if (known.has(row.recording_id)) return false
          known.add(row.recording_id)
          return true
        }))
        if (page.next_offset === cursor) break
        cursor = page.next_offset
        current.next_offset = cursor
      }
      if (alive && generation === requested) snapshot.value = current
    } catch (reason) {
      if (alive && generation === requested && !snapshot.value) error.value = downloadError(reason)
    } finally {
      reading = false
      schedule()
    }
  }

  async function command(action: AndroidDownloadControl) {
    if (!alive || busy.value) return
    generation++
    busy.value = true
    error.value = ''
    try {
      const current = await androidDownloads.control(action)
      if (alive) snapshot.value = current
      limit = 30
    } catch (reason) {
      if (alive) error.value = downloadError(reason)
    } finally {
      busy.value = false
      schedule()
    }
  }
  async function more() {
    const next = snapshot.value?.next_offset
    if (next === null || next === undefined || busy.value || moreBusy.value) return
    generation++
    moreBusy.value = true
    try {
      const page = await androidDownloads.read(next, 30)
      if (alive && snapshot.value) {
        const known = new Set(snapshot.value.items.map(row => row.recording_id))
        snapshot.value = { ...page, next_offset: page.next_offset === next ? null : page.next_offset, items: [...snapshot.value.items, ...page.items.filter(row => !known.has(row.recording_id))] }
        limit = snapshot.value.items.length
      }
    } catch (reason) { if (alive) error.value = downloadError(reason) }
    finally { moreBusy.value = false; schedule() }
  }
  function visibility() {
    if (document.hidden) clearTimeout(timer)
    else void refresh()
  }
  onMounted(() => {
    document.addEventListener('visibilitychange', visibility)
    void refresh()
  })
  onUnmounted(() => {
    alive = false
    clearTimeout(timer)
    document.removeEventListener('visibilitychange', visibility)
  })
  return { snapshot, error, busy, moreBusy, command, refresh, more }
}
