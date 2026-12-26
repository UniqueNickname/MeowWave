import type { InjectionKey } from 'vue'
import type { StorageQueue } from '../../../shared/platform'
import type { DownloadStatus, QueuedDownload } from '../../../shared/platform/downloads'
import { inject, onScopeDispose, provide, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readStorageOverview } from '../../../shared/platform'
import { authorizeStorageMonochrome } from '../../../shared/platform/music'
import { notify } from '../../../shared/ui'

const AUTH_REQUIRED = 'MONOCHROME_AUTH_REQUIRED'
const retryKey: InjectionKey<(id: string) => void> = Symbol('monochrome-challenge-retry')

export function useMonochromeChallengeRetry() {
  return inject(retryKey, () => {})
}

/** One interactive request for the current desktop profile, independent of the visible page. */
export function useStorageMonochromeChallenge(
  profile: () => string,
  enabled: () => boolean,
  monitorStorage: () => boolean,
  status: () => DownloadStatus | null,
  queue: () => QueuedDownload[],
  refresh: () => Promise<void>,
) {
  const { t } = useI18n()
  let activeProfile = profile()
  let running = false
  let runningProfile = ''
  let disposed = false
  const offered = new Set<string>()
  let storageJobs: StorageQueue['items'] = []

  function poll() {
    const currentProfile = profile()
    if (activeProfile !== currentProfile) {
      activeProfile = currentProfile
      offered.clear()
    }
    if (disposed || (!enabled() && !monitorStorage())) return
    const rows = enabled() ? queue() : []
    const active = enabled() ? status() : null
    const live = new Set(rows.map(row => row.recording_id ?? row.operation_id))
    const blocked = new Set(rows.filter(row => row.error === AUTH_REQUIRED).map(row => row.recording_id ?? row.operation_id))
    // A durable queue row supersedes stale foreground status for the same recording.
    if (active && active.phase !== 'ready' && active.phase !== 'canceled') {
      live.add(active.recording_id)
      if (!rows.some(row => row.recording_id === active.recording_id) && active.error === AUTH_REQUIRED) {
        blocked.add(active.recording_id)
      }
    }
    // Both queues may report the same recording. Automatic retries keep it live.
    for (const job of storageJobs) {
      if (job.status === 'completed' || job.status === 'cancelled') continue
      const id = job.recording_id ?? job.id
      live.add(id)
      if (job.error_code === AUTH_REQUIRED && (job.status === 'failed' || job.status === 'retry'))
        blocked.add(id)
    }
    for (const id of offered) {
      if (!live.has(id)) offered.delete(id)
    }
    if (running) {
      if (runningProfile === currentProfile) for (const id of blocked) offered.add(id)
      return
    }
    if (![...blocked].some(id => !offered.has(id))) return
    for (const id of blocked) offered.add(id)
    running = true
    runningProfile = currentProfile
    void authorizeStorageMonochrome().then(() => {
      if (!disposed && profile() === currentProfile) notify.success(t('monochromeSessionShared'))
    }).catch(() => {
      // Dismissal is not a new job; don't reopen the challenge on every poll.
      if (!disposed && profile() === currentProfile) notify.error(t('monochromeAuthenticationRequired'))
    }).finally(() => {
      running = false
      if (!disposed && profile() === currentProfile) void refresh().catch(() => {})
      poll()
    })
  }
  provide(retryKey, (id) => {
    if (running) return
    offered.delete(id)
    poll()
  })
  watch([profile, monitorStorage], ([, allowed], _, onCleanup) => {
    if (!allowed) return
    let stopped = false
    let timer: ReturnType<typeof setTimeout>
    async function readJobs() {
      try {
        const overview = await readStorageOverview()
        if (stopped || !monitorStorage()) return
        storageJobs = overview?.queue.items ?? []
        poll()
      } catch {
        // A failed read does not mean the blocked jobs have disappeared.
      } finally {
        if (!stopped) timer = setTimeout(readJobs, 10_000)
      }
    }
    onCleanup(() => {
      stopped = true
      clearTimeout(timer)
      storageJobs = []
    })
    void readJobs()
  }, { immediate: true, flush: 'sync' })
  watch([profile, enabled, status, queue], poll, { immediate: true, flush: 'post' })
  onScopeDispose(() => { disposed = true })
}
