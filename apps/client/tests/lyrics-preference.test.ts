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

const a: LyricsVariant = {
  id: `lrclib:${'a'.repeat(64)}`, source: 'lrclib', cached: true, sync: 'line', language: null,
  text: { format: 'lrc', offset_ms: 0, lines: [{ text: 'First fixture', timestamp_ms: 0 }] },
}
const b: LyricsVariant = {
  id: `lrc_red:${'b'.repeat(64)}`, source: 'lrc_red', cached: false, sync: 'plain', language: 'en',
  text: { format: 'plain', offset_ms: 0, lines: [{ text: 'Second fixture' }] },
}
const query: LyricsQuery = { recording_id: 'recording-fixture', title: 'Track', artist: 'Artist', version_kind: 'original' }

function session(owner: string, version = 'original') {
  const scope = effectScope()
  const workspace = scope.run(() => useLyricsWorkspace({ ...query, version_kind: version }, ref({ position_ms: 0, user_offset_ms: 0 }), owner))!
  return { scope, workspace }
}

it('changes already loaded choices without transport, restores only exact preferences, and falls back offline', async () => {
  const response = { text: a.text, cached: true, error: null, automatic_id: a.id, variants: [a, b] }
  vi.mocked(invoke).mockResolvedValue(response)
  const first = session('profile-a')
  await vi.waitFor(() => expect(first.workspace.text.value).toEqual(a.text))
  first.workspace.chooseVariant(b.id)
  expect(first.workspace.text.value).toEqual(b.text)
  expect(first.workspace.provider.value).toBe('lrc_red')
  expect(invoke).toHaveBeenCalledTimes(1)
  expect(JSON.stringify(Object.values(localStorage))).not.toContain('Second fixture')
  first.scope.stop()

  const restored = session('profile-a')
  await vi.waitFor(() => expect(restored.workspace.text.value).toEqual(b.text))
  restored.scope.stop()
  for (const [owner, version] of [['profile-b', 'original'], ['profile-a', 'live']] as const) {
    const independent = session(owner, version)
    await vi.waitFor(() => expect(independent.workspace.text.value).toEqual(a.text))
    independent.scope.stop()
  }
  vi.mocked(invoke).mockResolvedValue({ ...response, variants: [a] })
  const offline = session('profile-a')
  await vi.waitFor(() => expect(offline.workspace.text.value).toEqual(a.text))
  expect(offline.workspace.preferredUnavailable.value).toBe(true)
  expect(offline.workspace.offlineCached.value).toBe(true)
  offline.workspace.chooseVariant('automatic')
  expect(offline.workspace.preferredUnavailable.value).toBe(false)
  expect(offline.workspace.selectedVariant.value).toBe('automatic')
  offline.scope.stop()
  vi.mocked(invoke).mockResolvedValue(response)
  const reset = session('profile-a')
  await vi.waitFor(() => expect(reset.workspace.text.value).toEqual(a.text))
  reset.scope.stop()
})

it('never exposes a previous profile response or invents an option when nothing was found', async () => {
  let release!: (value: unknown) => void
  const pending = new Promise(resolve => { release = resolve })
  vi.mocked(invoke).mockReturnValueOnce(pending).mockResolvedValue({ text: null, error: null, cached: false })
  const owner = ref('profile-a')
  const scope = effectScope()
  try {
    const workspace = scope.run(() => useLyricsWorkspace(query, ref({ position_ms: 0, user_offset_ms: 0 }), owner))!
    owner.value = 'profile-b'
    await vi.waitFor(() => expect(workspace.loading.value).toBe(false))
    release({ text: b.text, error: null, cached: false, automatic_id: b.id, variants: [b] })
    await Promise.resolve()
    expect(workspace.variants.value).toEqual([])
    expect(workspace.text.value).toBeNull()
  } finally {
    scope.stop()
  }
})
