import type { AudioImportAction, AudioImportJob } from '../../../shared/platform'
import type { LocalAudioStart } from './useLocalAudioAutomatic'
import { computed, onScopeDispose, ref } from 'vue'
import { localAudioScan } from '../../../shared/platform'

/** Queue controller lives with the import session, not the queue display. */
export function useLocalAudioImportQueue() {
  const job = ref<AudioImportJob>()
  const logPath = ref<string>()
  const busy = ref(false)
  const error = ref(false)
  const ready = ref(false)
  const running = computed(() => job.value?.state === 'queued' || job.value?.state === 'active' || !!job.value?.stage)
  const inFlight = computed(() => busy.value || running.value || job.value?.state === 'paused')
  let next: number | undefined
  let disposed = false
  let statusToken = 0
  function stopPolling() { window.clearTimeout(next) }
  function schedule() {
    stopPolling()
    if (running.value && !disposed)
      next = window.setTimeout(() => { void refresh() }, 1200)
  }
  async function refresh() {
    if (disposed) return
    const token = ++statusToken
    try {
      const result = await localAudioScan({ operation: 'import_status', id: job.value?.id })
      if (!disposed && token === statusToken && result.kind === 'import_status') {
        job.value = result.job ?? undefined
        logPath.value = result.log_path ?? undefined
        error.value = false
      }
    } catch {
      if (!disposed && token === statusToken) error.value = true
    } finally {
      if (!disposed && token === statusToken) { ready.value = true; schedule() }
    }
  }
  async function act(change: AudioImportAction | LocalAudioStart) {
    if (disposed || busy.value) return false
    statusToken++
    busy.value = true
    error.value = false
    stopPolling()
    try {
      const saved = job.value
      const result = typeof change !== 'string'
        ? await localAudioScan({ operation: 'start_import', ...change })
        : saved && await localAudioScan({ operation: 'control_import', id: saved.id, revision: saved.revision, action: change })
      if (!result || result.kind !== 'import_status' || !result.job)
        throw new Error('Import acknowledgement missing')
      if (disposed) return false
      job.value = result.job
      logPath.value = result.log_path ?? undefined
      return true
    } catch {
      if (!disposed) {
        await refresh()
        if (!disposed) error.value = true
      }
      return false
    } finally {
      if (!disposed) { busy.value = false; schedule() }
    }
  }
  onScopeDispose(() => { disposed = true; statusToken++; stopPolling() })
  void refresh()
  return { job, logPath, busy, error, ready, inFlight, refresh, act }
}
