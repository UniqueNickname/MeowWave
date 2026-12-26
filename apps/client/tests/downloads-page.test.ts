import type { DownloadStatus, QueuedDownload } from '../src/shared/platform/downloads'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { enter, mount, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('shows actionable download errors beside the affected track and the timestamp on saved files', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const artwork = 'https://cdn-images.dzcdn.net/images/cover/abc/250x250.jpg'
  let dismissed = false
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_status') return {
      recording_id: 'active', phase: 'downloading', bytes: 20, error: null,
      attempt: { kind: 'provider', provider: 'soundcloud' },
    }
    if (command === 'download_list') return [{
      recording_id: 'saved', title: 'Saved track', artist: 'Example artist', album: 'Example album',
      size_bytes: 1048576, duration_ms: 90000, saved_at: 1700000000,
      file_details: {
        delivery: 'direct', origin: { provider: 'youtube', method: 'provider_download', confidence: 'verified_descriptor', source_url: null },
        audio: null,
      },
    }]
    if (command === 'download_discard') {
      dismissed = true
      return true
    }
    if (command === 'download_queue') return dismissed ? [] : [{
      operation_id: 'needs-retry', recording_id: 'failed', title: 'Failed track', artist: 'Example artist',
      album: 'Example album', artwork_key: artwork, source_key: 'external:youtube:abcdefghijk',
      phase: 'retry', error: 'DOWNLOAD_IDENTITY_MISMATCH', duration_ms: 183000,
    }]
    if (command === 'discovery_artwork') return 'data:image/jpeg;base64,/9j/'
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const panel = () => mount.querySelector('#downloads-panel')
  const row = () => [...(panel()?.querySelectorAll('li') ?? [])].find(item => item.textContent?.includes('Failed track'))
  await vi.waitFor(() => {
    expect(row()?.textContent).toContain('Example artist')
    expect(row()?.textContent).toContain('Example album · 3:03')
    expect(row()?.textContent).toContain('YouTube')
    expect(row()?.textContent).toContain('Audio duration does not match the recording metadata.')
    expect(row()?.querySelector('img')).not.toBeNull()
    expect([...panel()!.querySelectorAll('li')].find(item => item.textContent?.includes('Saved track'))?.textContent).toContain('1:30')
    expect(panel()?.querySelector('#download-queue-list')?.textContent).toContain('Current attempt: SoundCloud')
    expect(panel()?.querySelector('#download-saved-list')?.textContent).toContain('File source: YouTube')
    expect(panel()?.querySelector('#download-saved-list')?.textContent).not.toContain('Current attempt')
    expect(panel()?.querySelector('time')?.dateTime).toBe('2023-11-14T22:13:20.000Z')
  })
  const menu = panel()?.querySelector<HTMLButtonElement>('#download-saved-list button[aria-haspopup="dialog"]')
  expect(menu).toBeDefined()
  menu!.click()
  const details = () => [...document.querySelectorAll<HTMLDetailsElement>('dialog[open] details')]
    .find(item => item.querySelector('summary')?.textContent?.includes('Downloaded file details'))
  await vi.waitFor(() => expect(details()).toBeDefined())
  details()?.querySelector('summary')?.click()
  expect(details()?.open).toBe(true)
  expect(details()?.textContent).toContain('Direct download')
  expect(details()?.textContent).not.toContain('SoundCloud')
  document.querySelector<HTMLButtonElement>('dialog[open] button[aria-label="Close"]')?.click()

  row()?.querySelector<HTMLButtonElement>('[aria-label="Retry download"]')?.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_retry', { operationId: 'needs-retry' }))
  row()?.querySelector<HTMLButtonElement>('[aria-label="Remove task"]')?.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_discard', { operationId: 'needs-retry' }))
  await vi.waitFor(() => expect(row()).toBeUndefined())
  expect(invoke).not.toHaveBeenCalledWith('download_remove', expect.anything())
})

it('keeps Storage waits pending, shows real provider stages, and suppresses zero byte progress', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  let active: DownloadStatus = {
    recording_id: 'active', phase: 'waiting', bytes: 0, error: null,
    attempt: { kind: 'storage' },
  }
  let queued: QueuedDownload[] = [{
    operation_id: 'server-wait', recording_id: 'next', title: 'Storage pending',
    phase: 'retry', error: 'DOWNLOAD_STORAGE_WAITING',
  }]
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_status') return active
    if (command === 'download_list') return []
    if (command === 'download_queue') return queued
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const panel = () => mount.querySelector('#downloads-panel')
  const row = () => panel()?.querySelector('#download-queue-list li')
  await vi.waitFor(() => {
    expect(row()?.textContent).toContain('Waiting for Storage')
    expect(row()?.textContent).toContain('Shared Storage')
    expect(row()?.textContent).not.toContain('0.0 MiB')
    expect(panel()?.querySelector('#cancel-active-download')).not.toBeNull()
    expect(panel()?.textContent).toContain('Storage pending')
    expect(panel()?.textContent).not.toContain('Failed — waiting to retry')
    expect(panel()?.querySelector('[aria-label="Retry download"]')).toBeNull()
    expect(panel()?.querySelector('#clear-download-history')).toBeNull()
  })
  const statusCalls = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === 'download_status').length
  const before = statusCalls()
  active = { ...active, phase: 'failed', error: 'DOWNLOAD_STORAGE_WAITING' }
  await vi.waitFor(() => expect(statusCalls()).toBeGreaterThan(before), { timeout: 5000 })
  expect(row()?.textContent).toContain('Waiting for Storage')
  expect(row()?.textContent).not.toContain('Storage has not supplied the file yet')
  active = { ...active, phase: 'waiting', error: null }
  queued = [
    { ...queued[0]!, phase: 'queued', error: null, attempt: { kind: 'storage_provider', provider: 'youtube', stage: 'downloading' }, progress_bytes: 2097152 },
    { operation_id: 'active-remote', recording_id: 'active', title: 'Active remote', phase: 'waiting', error: null, attempt: { kind: 'storage_provider', provider: 'flacora', stage: 'searching' } },
  ]
  await vi.waitFor(() => {
    expect(row()?.textContent).toContain('Current attempt: Flacora · Searching for audio')
    const pending = panel()?.querySelector('#download-queue-list li:nth-child(2)')
    expect(pending?.textContent).toContain('Current attempt: YouTube · Downloading audio')
    expect(pending?.textContent).toContain('2.0 MiB')
  }, { timeout: 5000 })
  expect(row()?.textContent).not.toContain('0.0 MiB')
  active = { ...active, phase: 'waiting', error: null, bytes: 1048576, attempt: { kind: 'storage_provider', provider: 'flacora', stage: 'transferring' } }
  await vi.waitFor(() => expect(row()?.textContent).toContain('Current attempt: Flacora · Transferring to Storage'), { timeout: 5000 })
  expect(row()?.textContent).toContain('1.0 MiB')
  active = { ...active, phase: 'waiting', deferred: true, bytes: 0 }
  await vi.waitFor(() => {
    expect(panel()?.querySelector('#cancel-active-download')).toBeNull()
    const durable = [...(panel()?.querySelectorAll('#download-queue-list li') ?? [])].find(item => item.textContent?.includes('Active remote'))
    expect(durable?.textContent).toContain('Current attempt: Flacora · Searching for audio')
    expect(durable?.querySelector('[aria-label="Remove task"]')).not.toBeNull()
  }, { timeout: 5000 })
}, 20_000)
it('clears only download history, persists it across navigation and keeps new downloads visible', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const saved = { recording_id: 'saved', title: 'Saved track', size_bytes: 1048576, duration_ms: 90000, saved_at: 1700000000 }
  const queued = { operation_id: 'queued', recording_id: 'next', title: 'Queued track', phase: 'queued', error: null, duration_ms: 125000 }
  const failed = { operation_id: 'failed', recording_id: 'failed', title: 'Failed track', phase: 'retry', error: 'EXTERNAL_SOURCE_MISSING' }
  let downloads = [saved]
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return downloads
    if (command === 'download_queue') return [queued, failed]
    if (command === 'download_status') return { recording_id: 'active', phase: 'downloading', bytes: 1024, error: null }
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const panel = () => mount.querySelector('#downloads-panel')
  await vi.waitFor(() => {
    expect(panel()?.textContent).toContain('Saved track')
    expect(panel()?.textContent).toContain('Failed track')
    expect(panel()?.textContent).toContain('Queued track')
    expect([...panel()!.querySelectorAll('li')].find(item => item.textContent?.includes('Queued track'))?.textContent).toContain('2:05')
    expect(panel()?.querySelector('#cancel-active-download')).not.toBeNull()
  })
  mount.querySelector<HTMLButtonElement>('#clear-download-history')!.click()
  function expectCleared() {
    expect(panel()?.textContent).not.toContain('Saved track')
    expect(panel()?.textContent).not.toContain('Failed track')
    expect(panel()?.textContent).toContain('Queued track')
    expect(panel()?.querySelector('#cancel-active-download')).not.toBeNull()
  }
  await vi.waitFor(expectCleared)
  expect(invoke).not.toHaveBeenCalledWith('download_remove', expect.anything())
  expect(invoke).not.toHaveBeenCalledWith('download_cancel', expect.anything())
  mount.querySelector<HTMLButtonElement>('[aria-label="Home"]')!.click()
  await vi.waitFor(() => expect(panel()).toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  await vi.waitFor(expectCleared)
  downloads = [saved, { ...saved, recording_id: 'new', title: 'New track', saved_at: 1700000001 }]
  await vi.waitFor(() => expect(panel()?.textContent).toContain('New track'), { timeout: 4000 })
  expectCleared()
})

it('switches between songs, lyric checks and real embedding activity', async () => {
  let parallelism = 1
  const fallback = vi.mocked(invoke).getMockImplementation()!
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return [{ recording_id: 'song', title: 'Local song', size_bytes: 1024, duration_ms: 90000 }]
    if (command === 'lyrics_library_status') return { total: 3, found: 1, missing: 1, pending: 1, retry: 1, timing_samples: 8, average_lookup_ms: 4000, estimated_remaining_ms: 5000, tracks: [{ recording_id: 'song', phase: 'retry' }] }
    if (command === 'set_embedding_parallelism') {
      parallelism = (args as { parallelism: number }).parallelism
      return undefined
    }
    if (command === 'embedding_analysis_status') return { total: 3, complete: 1, retry: 0, model_known: true, phase: 'analyzing', recording_id: 'song', parallelism, active_count: parallelism === 1 ? 1 : 2, analyzing_count: 1, server_limit: 5, timing_samples: 5, average_analysis_ms: 30000, estimated_remaining_ms: 60000, tracks: [{ recording_id: 'song', phase: 'analyzing' }, ...(parallelism === 1 ? [] : [{ recording_id: 'another', phase: 'publishing' }])] }
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const panel = () => mount.querySelector('#downloads-panel')
  await vi.waitFor(() => expect(panel()?.textContent).toContain('Local song'))
  const selectTab = async (name: string) => {
    await vi.waitFor(() => {
      const button = panel()?.querySelector<HTMLButtonElement>(`#downloads-tab-${name}`)
      expect(button).toBeDefined()
      if (button!.getAttribute('aria-pressed') !== 'true') button!.click()
      expect(button!.getAttribute('aria-pressed')).toBe('true')
    })
  }
  await selectTab('lyrics')
  await vi.waitFor(() => {
    expect(panel()?.textContent).toContain('Processed 2 of 3')
    expect(panel()?.textContent).toContain('Waiting to retry')
    expect(panel()?.textContent).toContain('Average lookup per track')
    expect(panel()?.textContent).toContain('4 s')
    expect(panel()?.textContent).toContain('Estimated time remaining')
    expect(panel()?.textContent).toContain('5 s')
    expect(panel()?.textContent).toContain('Measured tracks: 8')
    expect(panel()?.querySelector('[role="status"]')).toBeNull()
  })
  await selectTab('embeddings')
  await vi.waitFor(() => {
    expect(panel()?.textContent).toContain('Generating embedding')
    expect(panel()?.textContent).toContain('Processed 1 of 3')
    expect(panel()?.textContent).toContain('Average per track')
    expect(panel()?.textContent).toContain('30 s')
    expect(panel()?.textContent).toContain('Estimated time remaining')
    expect(panel()?.textContent).toContain('1 min')
    expect(panel()?.textContent).toContain('Measured tracks: 5')
    expect(panel()?.textContent).toContain('Local song')
  })
  expect(panel()?.querySelector('[role="status"]')).toBeNull()
  panel()?.querySelector<HTMLButtonElement>('#embedding-parallelism')?.click()
  await vi.waitFor(() => expect(document.querySelector('[role="option"][data-value="20"]')).not.toBeNull())
  document.querySelector<HTMLElement>('[role="option"][data-value="20"]')?.click()
  await vi.waitFor(() => {
    expect(invoke).toHaveBeenCalledWith('set_embedding_parallelism', { parallelism: 20 })
    expect(panel()?.querySelector('#embedding-parallelism')?.textContent).toContain('20')
    expect(panel()?.textContent).toContain('1 / 20')
    expect(panel()?.textContent).toContain('Other active stages: 1')
    expect(panel()?.textContent).toContain('Server allows up to 5 simultaneous analyses')
    expect(panel()?.textContent).toContain('Publishing embedding to server')
  }, { timeout: 4000 })
  await selectTab('audio')
  await vi.waitFor(() => expect(panel()?.textContent).toContain('Saved on this device'))
})

it('marks a failed lyric check missing without removing the audio', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  let marked = false
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return [{ recording_id: 'song', title: 'Failed lyric', size_bytes: 1024, duration_ms: 90000 }]
    if (command === 'lyrics_library_status') return {
      total: 1, found: 0, missing: Number(marked), pending: Number(!marked), retry: Number(!marked),
      timing_samples: 0, average_lookup_ms: null, estimated_remaining_ms: null,
      tracks: [{ recording_id: 'song', phase: marked ? 'missing' : 'retry' }],
      last_failure: marked ? null : { recording_id: 'song', phase: 'retry', last_error: 'response', failures: 8 },
    }
    if (command === 'lyrics_backfill_plan') return { deferred_until: [Number.MAX_SAFE_INTEGER], wait_ms: 0 }
    if (command === 'lyrics_mark_missing') {
      marked = true
      return undefined
    }
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const panel = () => mount.querySelector('#downloads-panel')
  await vi.waitFor(() => expect(panel()?.textContent).toContain('Failed lyric'))
  await vi.waitFor(() => {
    const tab = panel()?.querySelector<HTMLButtonElement>('#downloads-tab-lyrics')
    expect(tab).toBeDefined()
    if (tab!.getAttribute('aria-pressed') !== 'true') tab!.click()
    expect(tab!.getAttribute('aria-pressed')).toBe('true')
  })
  const button = () => panel()?.querySelector<HTMLButtonElement>('#lyrics-mark-missing-song')
  await vi.waitFor(() => {
    expect(panel()?.textContent).toContain('Waiting to retry')
    expect(button()?.textContent).toContain('Mark as no lyrics')
  }, { timeout: 4000 })
  button()!.click()
  await vi.waitFor(() => {
    expect(invoke).toHaveBeenCalledWith('lyrics_mark_missing', { recordingId: 'song' })
    expect(panel()?.textContent).toContain('Processed 1 of 1')
    expect(panel()?.textContent).not.toContain('Failed lyric')
  }, { timeout: 4000 })
  expect(invoke).not.toHaveBeenCalledWith('download_remove', expect.anything())
})

it('offers a manual YouTube source only for a failed source and validates the link', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return []
    if (command === 'download_queue') return [
      { operation_id: 'failed-manual', recording_id: 'failed-recording', title: 'Missing source', phase: 'retry', error: 'EXTERNAL_SOURCE_MISSING' },
      { operation_id: 'queued', recording_id: 'next', title: 'Queued track', phase: 'queued', error: null },
    ]
    if (command === 'download_start') return undefined
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const links = () => mount.querySelectorAll<HTMLButtonElement>('#downloads-panel [aria-label="Select audio source"]')
  await vi.waitFor(() => expect(links()).toHaveLength(1))
  links()[0]!.click()
  await vi.waitFor(() => expect(mount.querySelector('#manual-youtube-url')).not.toBeNull())
  const override = mount.querySelector<HTMLInputElement>('#manual-youtube-ignore-duration')!
  expect(override.checked).toBe(false)
  enter('#manual-youtube-url', 'https://example.test/watch?v=abcdefghijk')
  submit('form:has(#manual-youtube-url)')
  await vi.waitFor(() => expect(mount.querySelector('[aria-labelledby="manual-youtube-title"] [role="alert"]')).not.toBeNull())
  expect(invoke).not.toHaveBeenCalledWith('download_start', expect.anything())
  override.click()
  expect(override.checked).toBe(true)
  enter('#manual-youtube-url', 'https://youtu.be/abcdefghijk')
  mount.querySelector<HTMLButtonElement>('#manual-source-file-tab')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#manual-source-file-tab')?.getAttribute('aria-selected')).toBe('true'))
  expect(mount.querySelector<HTMLElement>('#manual-source-link-panel')?.style.display).toBe('none')
  expect(invoke).not.toHaveBeenCalledWith('download_import_file', expect.anything())
  mount.querySelector<HTMLButtonElement>('#manual-source-link-tab')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#manual-source-link-tab')?.getAttribute('aria-selected')).toBe('true'))
  expect(mount.querySelector<HTMLInputElement>('#manual-youtube-url')?.value).toBe('https://youtu.be/abcdefghijk')
  expect(override.checked).toBe(true)
  submit('form:has(#manual-youtube-url)')
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_start', { recordingId: 'failed-recording', youtubeId: 'abcdefghijk', ignoreDuration: true }))
})


it('queues a local audio selection for the exact failed recording while another download runs', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const queued = { operation_id: 'local-file:queued', recording_id: 'failed-recording', title: 'Missing source', phase: 'queued', error: null, source_key: 'local-file' }
  let releaseQueue!: () => void
  const blockedPoll = new Promise<void>(resolve => { releaseQueue = resolve })
  const attach = vi.fn<() => Promise<string | null>>()
    .mockRejectedValueOnce('AUDIO_LINK_STORAGE_UNAVAILABLE')
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce(queued.operation_id)
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return []
    if (command === 'download_queue') {
      if (attach.mock.calls.length >= 3) {
        await blockedPoll
        return [queued]
      }
      return [{ operation_id: 'failed-file', recording_id: 'failed-recording', title: 'Missing source', phase: 'retry', error: 'EXTERNAL_SOURCE_MISSING' }]
    }
    if (command === 'download_status') return { recording_id: 'other-recording', phase: 'downloading', bytes: 42, error: null }
    if (command === 'download_import_file') return attach()
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const source = () => mount.querySelector<HTMLButtonElement>('#downloads-panel [aria-label="Select audio source"]')
  await vi.waitFor(() => expect(source()).not.toBeNull())
  source()!.click()
  const button = () => mount.querySelector<HTMLButtonElement>('#manual-audio-upload button')
  await vi.waitFor(() => expect(mount.querySelector('#manual-source-file-tab')).not.toBeNull())
  expect(mount.querySelector<HTMLElement>('#manual-source-file-panel')?.style.display).toBe('none')
  mount.querySelector<HTMLButtonElement>('#manual-source-file-tab')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#manual-source-file-tab')?.getAttribute('aria-selected')).toBe('true'))
  expect(mount.querySelector('#manual-audio-upload')?.textContent).toContain('MP3 · M4A · FLAC · WAV')
  expect(mount.querySelector<HTMLElement>('#manual-source-link-panel')?.style.display).toBe('none')
  expect(attach).not.toHaveBeenCalled()
  button()!.click()
  await vi.waitFor(() => expect(mount.querySelector('[aria-labelledby="manual-youtube-title"] [role="alert"]')?.textContent).not.toBeUndefined())
  expect(invoke).toHaveBeenCalledWith('download_import_file', { request: { recording_id: 'failed-recording', discovery_id: null, title: 'Missing source', artist: null, album: null, duration_ms: null } })
  await vi.waitFor(() => expect(button()?.disabled).toBe(false))
  button()!.click()
  await vi.waitFor(() => expect(attach).toHaveBeenCalledTimes(2))
  await vi.waitFor(() => expect(button()?.disabled).toBe(false))
  try {
    button()!.click()
    await vi.waitFor(() => expect(button()).toBeNull())
    const row = () => [...mount.querySelectorAll('#downloads-panel li')].find(item => item.textContent?.includes('Missing source'))
    expect(row()?.textContent).toContain('Waiting to download')
    expect(row()?.textContent).toContain('Local file')
    expect(row()?.querySelector('[title="EXTERNAL_SOURCE_MISSING"]')).toBeNull()
    expect(source()).toBeNull()
  } finally {
    releaseQueue()
  }
  expect(invoke).not.toHaveBeenCalledWith('download_start', expect.anything())
})

it('reviews duration mismatches, opens the selected video without downloading and queues the explicit trim mode', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const failed = { operation_id: 'mismatch', recording_id: 'recording', title: 'Idol', phase: 'retry', error: 'DOWNLOAD_IDENTITY_MISMATCH', duration_ms: 213000 }
  const candidate = { video_id: 'abcdefghijk', title: 'Idol music video', channel: 'Artist', expected_ms: 213000, actual_ms: 226000 }
  let accepted = false
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return []
    if (command === 'download_queue') return accepted
      ? [{ ...failed, operation_id: 'local-file:review', phase: 'queued', error: null, source_key: 'local-file:youtube' }]
      : [failed]
    if (command === 'download_review_candidates') return [candidate, { ...candidate, video_id: '0123456789A' }]
    if (command === 'download_review_open') return undefined
    if (command === 'download_review_decide') {
      if ((args as { mode: string }).mode === 'reject') return null
      accepted = true
      return 'local-file:review'
    }
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const review = () => mount.querySelector<HTMLButtonElement>('#downloads-panel [aria-label="Review found sources"]')
  await vi.waitFor(() => expect(review()).not.toBeNull())
  review()!.click()
  const dialog = () => mount.querySelector('[aria-labelledby="manual-youtube-title"]')
  const buttons = (label: string) => [...(dialog()?.querySelectorAll<HTMLButtonElement>('button') ?? [])]
    .filter(button => button.textContent?.trim() === label)
  await vi.waitFor(() => expect(buttons('Open source and listen')).toHaveLength(2))
  expect(dialog()?.textContent).toContain('Expected: 3:33 · Found: 3:46')
  buttons('Open source and listen')[0]!.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_review_open', { recordingId: 'recording', discoveryId: null, videoId: candidate.video_id }))
  expect(invoke).not.toHaveBeenCalledWith('download_review_decide', expect.anything())
  buttons('Reject source')[1]!.click()
  await vi.waitFor(() => expect(buttons('Open source and listen')).toHaveLength(1))
  buttons('Remove trailing silence')[0]!.click()
  await vi.waitFor(() => expect(dialog()).toBeNull())
  expect(invoke).toHaveBeenCalledWith('download_review_decide', expect.objectContaining({ videoId: candidate.video_id, mode: 'silence' }))
  expect(invoke).not.toHaveBeenCalledWith('download_start', expect.anything())
})

it('queues an explicit VK source on the failed-download page without starting provider search', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const failed = { operation_id: 'failed-vk', recording_id: 'failed-recording', title: 'Missing source', phase: 'retry', error: 'EXTERNAL_SOURCE_MISSING', duration_ms: 254000 }
  let accepted = false
  const importFile = vi.fn().mockRejectedValueOnce('CRAWLORA_KEY_REQUIRED').mockImplementation(async () => {
    accepted = true
    return 'local-file:vk-task'
  })
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return []
    if (command === 'download_queue') return accepted
      ? [{ ...failed, operation_id: 'local-file:vk-task', phase: 'queued', error: null, source_key: 'local-file:vk' }]
      : [failed]
    if (command === 'download_import_file') return importFile()
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const source = () => mount.querySelector<HTMLButtonElement>('#downloads-panel [aria-label="Select audio source"]')
  await vi.waitFor(() => expect(source()).not.toBeNull())
  source()!.click()
  await vi.waitFor(() => expect(mount.querySelector('#manual-youtube-url')).not.toBeNull())
  enter('#manual-youtube-url', 'https://vk.com/audio-123_456')
  submit('form:has(#manual-youtube-url)')
  await vi.waitFor(() => expect(mount.querySelector('[aria-labelledby="manual-youtube-title"] [role="alert"]')?.textContent).toContain('Crawlora API key'))
  await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#confirm-manual-youtube')?.disabled).toBe(false))
  submit('form:has(#manual-youtube-url)')
  await vi.waitFor(() => expect(mount.querySelector('#manual-youtube-url')).toBeNull())
  expect(invoke).toHaveBeenCalledWith('download_import_file', {
    vkAudioId: '-123_456',
    request: { recording_id: 'failed-recording', discovery_id: null, title: 'Missing source', artist: null, album: null, duration_ms: 254000 },
  })
  expect(mount.querySelector('#downloads-panel')?.textContent).toContain('VK Music')
  expect(invoke).not.toHaveBeenCalledWith('download_start', expect.anything())
  expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
})

it('bounds mounted rows and restores the saved page without reading the full inventory again', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const files = Array.from({ length: 1_000 }, (_, i) => ({
    recording_id: `fixture-${i}`, title: `Fixture track ${i}`,
    size_bytes: 1024, duration_ms: 90_000, saved_at: 1700000000 + i,
  }))
  const full = vi.fn()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_inventory_snapshot') {
      const options = args as { preview?: boolean; knownRevision?: string; reconcile?: boolean; recordingIds?: string[] }
      if (options.recordingIds) {
        const requested = new Set(options.recordingIds)
        return { revision: 'stable', items: files.filter(item => requested.has(item.recording_id)) }
      }
      if (options.preview) return { revision: 'stable', items: files.slice(0, 40), preview_total: files.length }
      if (options.reconcile) return { revision: 'stable', unavailable_ids: [] }
      if (options.knownRevision === 'stable') return { revision: 'stable' }
      full()
      return { revision: 'stable', items: files }
    }
    if (command === 'download_queue') return []
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const rows = () => [...mount.querySelectorAll('#download-saved-list li')]
  await vi.waitFor(() => expect(rows()[0]?.textContent).toContain('Fixture track 0'))
  expect(rows().length).toBeLessThanOrEqual(36)
  expect(full).toHaveBeenCalledTimes(1)
  const next = [...mount.querySelectorAll<HTMLButtonElement>('#downloads-panel button')].find(button => button.textContent?.trim() === 'Next page')!
  next.focus()
  next.click()
  await vi.waitFor(() => expect(rows()[0]?.textContent).not.toContain('Fixture track 0'))
  const pageStart = rows()[0]?.querySelector('strong')?.textContent
  expect(document.activeElement).toBe(next)
  mount.querySelector<HTMLButtonElement>('[aria-label="Home"]')!.click()
  await vi.waitFor(() => expect(rows()).toHaveLength(0))
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  await vi.waitFor(() => expect(rows()[0]?.querySelector('strong')?.textContent).toBe(pageStart))
  expect(full).toHaveBeenCalledTimes(1)
})
