import type { DownloadItem, DownloadStatus, QueuedDownload } from '../../../shared/platform/downloads'
import { shallowRef, watch } from 'vue'
import { readPreference, writePreference } from '../../../shared/preferences'

interface HiddenHistory {
  saved: string[]
  failed: string[]
  status: string | null
}

function emptyHistory(): HiddenHistory {
  return { saved: [], failed: [], status: null }
}

function readHistory(key: string): HiddenHistory {
  try {
    const value = JSON.parse(readPreference(key) ?? 'null') as Partial<HiddenHistory> | null
    if (value && Array.isArray(value.saved) && Array.isArray(value.failed)) {
      return {
        saved: value.saved.filter(item => typeof item === 'string'),
        failed: value.failed.filter(item => typeof item === 'string'),
        status: typeof value.status === 'string' ? value.status : null,
      }
    }
  } catch {
    // Invalid preferences must not hide downloads.
  }
  return emptyHistory()
}

function savedKey(item: DownloadItem) {
  return JSON.stringify([item.recording_id, item.saved_at ?? null])
}

function failureKey(item: QueuedDownload) {
  return JSON.stringify([item.operation_id, item.error])
}

function statusKey(status: DownloadStatus) {
  return JSON.stringify([status.recording_id, status.phase, status.error])
}

function failed(item: QueuedDownload) {
  return item.phase === 'retry' || Boolean(item.error)
}

function terminal(status: DownloadStatus) {
  return status.phase === 'failed' || status.phase === 'canceled' || status.phase === 'ready'
}

// The download inventory and retry scheduler are independent from this view.
// Dismiss only the history currently shown, scoped to this server/account.
export function useDownloadHistory(profile: () => string) {
  const hidden = shallowRef(emptyHistory())
  function key() {
    return `meowwave.download-history:${profile()}`
  }
  watch(profile, () => { hidden.value = readHistory(key()) }, { immediate: true, flush: 'sync' })

  function persist(next: HiddenHistory) {
    hidden.value = next
    return writePreference(key(), JSON.stringify(next))
  }

  function visibleSaved(items: readonly DownloadItem[]) {
    const dismissed = new Set(hidden.value.saved)
    return items.filter(item => !dismissed.has(savedKey(item)))
  }

  function visibleJobs(jobs: readonly QueuedDownload[]) {
    const dismissed = new Set(hidden.value.failed)
    return jobs.filter(item => !failed(item) || !dismissed.has(failureKey(item)))
  }

  function visibleStatus(status: DownloadStatus | null) {
    return status && (!terminal(status) || hidden.value.status !== statusKey(status)) ? status : null
  }

  function observe(items: readonly DownloadItem[], jobs: readonly QueuedDownload[], status: DownloadStatus | null) {
    const previous = hidden.value
    if (!previous.saved.length && !previous.failed.length && !previous.status) return
    const saved = previous.saved.length ? new Set(items.map(savedKey)) : new Set<string>()
    const failures = previous.failed.length ? new Set(jobs.filter(failed).map(failureKey)) : new Set<string>()
    const next = {
      saved: previous.saved.filter(item => saved.has(item)),
      failed: previous.failed.filter(item => failures.has(item)),
      status: status && terminal(status) && previous.status === statusKey(status) ? previous.status : null,
    }
    if (next.saved.length !== previous.saved.length || next.failed.length !== previous.failed.length || next.status !== previous.status) {
      persist(next)
    }
  }

  function clear(items: readonly DownloadItem[], jobs: readonly QueuedDownload[], status: DownloadStatus | null) {
    return persist({
      saved: items.map(savedKey),
      failed: jobs.filter(failed).map(failureKey),
      status: status && terminal(status) ? statusKey(status) : null,
    })
  }

  function dismissStatus(status: DownloadStatus) {
    return terminal(status) && persist({ ...hidden.value, status: statusKey(status) })
  }

  return { visibleSaved, visibleJobs, visibleStatus, observe, clear, dismissStatus }
}
