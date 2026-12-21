import type { LyricsQuery, LyricsVariant } from '../src/features/lyrics/model/types'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, expect, it, vi } from 'vitest'
import { effectScope, ref } from 'vue'
import { useLyricsWorkspace } from '../src/features/lyrics'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

beforeEach(() => {
  localStorage.clear()
  vi.mocked(invoke).mockReset()
})

const recording = '4cc40982-4313-40d3-8898-c44597214636'
const query: LyricsQuery = { recording_id: recording, title: 'Fixture title', artist: 'Fixture artist', version_kind: 'original' }
const source: LyricsVariant = {
  id: `lrclib:${'a'.repeat(64)}`, source: 'lrclib', cached: true, sync: 'plain',
  text: { format: 'plain', offset_ms: 0, lines: [{ text: 'Fixture words' }] },
}
const candidate: LyricsVariant = {
  id: `local_alignment:${'c'.repeat(64)}`, source: 'local_alignment', cached: true, sync: 'word',
  text: { format: 'lrc', offset_ms: 0, lines: [{ text: 'Fixture words', timestamp_ms: 1300 }] },
}
const response = { text: source.text, error: null, cached: true, automatic_id: source.id, variants: [source] }
const completed = { available: true, configured: true, state: 'completed', coverage: 1, confidence: 0.8, candidate }

function actionCalls() {
  return vi.mocked(invoke).mock.calls.filter(([command]) => command === 'lyrics_alignment')
}

it('only inspects opened local lyrics and preserves Automatic when a derived version becomes ready', async () => {
  const scope = effectScope()
  const track = ref(query)
  vi.mocked(invoke).mockImplementation(async command => command === 'lyrics_resolve' ? response : completed)
  try {
    const workspace = scope.run(() => useLyricsWorkspace(track, ref({ position_ms: 0, user_offset_ms: 0 }), 'profile'))!
    await vi.waitFor(() => expect(workspace.text.value).toEqual(source.text))
    expect(actionCalls()).toHaveLength(0)
    const closePanel = workspace.observeTiming()
    await vi.waitFor(() => expect(workspace.alignment.status.value?.state).toBe('completed'))
    expect(workspace.variants.value).toEqual([source, candidate])
    expect(workspace.selectedVariant.value).toBe('automatic')
    expect(workspace.text.value).toEqual(source.text)
    track.value = { ...query }
    await Promise.resolve()
    expect(actionCalls()).toHaveLength(1)
    workspace.chooseVariant(candidate.id)
    expect(workspace.text.value).toEqual(candidate.text)
    expect(JSON.stringify(actionCalls())).not.toContain('Fixture words')
    closePanel()
  } finally {
    scope.stop()
  }

  const reopened = effectScope()
  try {
    const workspace = reopened.run(() => useLyricsWorkspace(query, ref({ position_ms: 0, user_offset_ms: 0 }), 'profile'))!
    workspace.observeTiming()
    await vi.waitFor(() => expect(workspace.selectedVariant.value).toBe(candidate.id))
  } finally {
    reopened.stop()
  }
})

it('discards old alignment responses and never checks an ineligible lrc.red-only recording', async () => {
  const scope = effectScope()
  const track = ref(query)
  const red = { ...source, cached: false, source: 'lrc_red' }
  let release: (value: unknown) => void = () => {}
  vi.mocked(invoke).mockImplementation((command, args) => {
    if (command === 'lyrics_alignment') return new Promise(resolve => { release = resolve })
    return Promise.resolve((args as { query?: { title: string } })?.query?.title === query.title
      ? response
      : { ...response, cached: false, provider: 'lrc_red', variants: [red] })
  })
  try {
    const workspace = scope.run(() => useLyricsWorkspace(track, ref({ position_ms: 0, user_offset_ms: 0 }), 'profile'))!
    workspace.observeTiming()
    await vi.waitFor(() => expect(actionCalls()).toHaveLength(1))
    track.value = { ...query, recording_id: '0a97e75b-c2a1-4a8e-ab54-d1c113abe61a', title: 'Different' }
    await vi.waitFor(() => expect(workspace.variants.value).toEqual([red]))
    release(completed)
    await Promise.resolve()
    expect(actionCalls()).toHaveLength(1)
    expect(workspace.alignment.status.value).toBeNull()
    expect(workspace.variants.value).toEqual([red])
  } finally {
    scope.stop()
  }
})

it('sends one user mutation, drops a late poll, and stops polling with the last panel', async () => {
  const scope = effectScope()
  vi.useFakeTimers()
  let release: (value: unknown) => void = () => {}
  let statusCalls = 0
  vi.mocked(invoke).mockImplementation((command, args) => {
    if (command === 'lyrics_resolve') return Promise.resolve(response)
    if (command !== 'lyrics_alignment') return Promise.resolve(null)
    switch ((args as { request?: { action: string } })?.request?.action) {
      case 'status':
        if (statusCalls++ === 0) return Promise.resolve({ available: true, configured: true })
        return new Promise(resolve => { release = resolve })
      case 'enqueue':
        return Promise.resolve({ available: true, configured: true, state: 'running' })
      case 'pause':
        return Promise.resolve({ available: true, configured: true, state: 'paused' })
      default:
        return Promise.resolve(null)
    }
  })
  try {
    const workspace = scope.run(() => useLyricsWorkspace(query, ref({ position_ms: 0, user_offset_ms: 0 }), 'profile'))!
    const close = workspace.observeTiming()
    await vi.advanceTimersByTimeAsync(0)
    workspace.alignment.act('enqueue')
    workspace.alignment.act('enqueue')
    await vi.advanceTimersByTimeAsync(2000)
    expect(statusCalls).toBe(2)
    workspace.alignment.act('pause')
    await vi.advanceTimersByTimeAsync(0)
    release(completed)
    await vi.advanceTimersByTimeAsync(0)
    expect(workspace.alignment.status.value?.state).toBe('paused')
    expect(workspace.variants.value).toEqual([source])
    close()
    await vi.advanceTimersByTimeAsync(6000)
    expect(actionCalls().map(([, args]) => (args as { request: { action: string } }).request.action)).toEqual(['status', 'enqueue', 'status', 'pause'])
  } finally {
    scope.stop()
    vi.useRealTimers()
  }
})
