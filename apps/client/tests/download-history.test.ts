import type { DownloadItem, DownloadStatus, QueuedDownload } from '../src/shared/platform/downloads'
import { beforeEach, expect, it } from 'vitest'
import { effectScope, ref } from 'vue'
import { useDownloadHistory } from '../src/features/manage-downloads/model/useDownloadHistory'

const saved: DownloadItem = { recording_id: 'saved', title: 'Saved', duration_ms: 90000, size_bytes: 1024, saved_at: 123 }
const failure: QueuedDownload = { operation_id: 'job', recording_id: 'track', title: 'Track', phase: 'retry', error: 'EXTERNAL_SOURCE_MISSING' }
const status: DownloadStatus = { recording_id: 'track', phase: 'failed', error: 'EXTERNAL_SOURCE_MISSING', bytes: 0 }

beforeEach(() => localStorage.clear())

it('keeps new activity visible and scopes dismissed history by profile', () => {
  const profile = ref('first')
  const scope = effectScope()
  try {
    const history = scope.run(() => useDownloadHistory(() => profile.value))!
    expect(history.clear([saved], [failure], status)).toBe(true)
    expect(history.visibleSaved([saved])).toEqual([])
    expect(history.visibleJobs([failure])).toEqual([])
    expect(history.visibleStatus(status)).toBeNull()
    profile.value = 'second'
    expect(history.visibleSaved([saved])).toEqual([saved])
    expect(history.visibleJobs([failure])).toEqual([failure])
    expect(history.visibleStatus(status)).toEqual(status)
    profile.value = 'first'
    expect(history.visibleSaved([saved])).toEqual([])
    const active: QueuedDownload = { ...failure, phase: 'queued', error: null }
    const downloading: DownloadStatus = { ...status, phase: 'downloading', error: null }
    expect(history.visibleJobs([active])).toEqual([active])
    expect(history.visibleStatus(downloading)).toEqual(downloading)
    history.observe([saved], [active], downloading)
    expect(history.visibleJobs([failure])).toEqual([failure])
    expect(history.visibleStatus(status)).toEqual(status)
    const redownloaded = { ...saved, saved_at: 124 }
    expect(history.visibleSaved([redownloaded])).toEqual([redownloaded])
  } finally {
    scope.stop()
  }
})
