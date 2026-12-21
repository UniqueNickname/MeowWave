import type { LyricsEditStatus } from '../src/features/lyrics/model/edit'
import type { LyricsText } from '../src/features/lyrics/model/types'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope, ref, watch } from 'vue'
import { useLyricsWorkspace } from '../src/features/lyrics'
import { useLyricsEdit } from '../src/features/lyrics/model/edit'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

const query = { recording_id: 'a06a23c7-cf73-46a9-917e-595066dab2f2', title: 'Fixture', artist: 'Fixture' }
const id = `lrclib:${'a'.repeat(64)}`
const text: LyricsText = { format: 'lrc', offset_ms: 200, lines: [
  { text: 'First', timestamp_ms: 1000 }, { text: 'Second', timestamp_ms: 2000 },
] }
const initial: LyricsEditStatus = { eligible: true, revision: 0, offset_ms: 0, locked: false }

interface Request { action: string; query: typeof query; variant_id: string; expected_revision?: number; delta_ms?: number; lines?: string[] }

function mockRevision(start = initial) {
  let status = { ...start }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'lyrics_resolve') return { text, cached: true, error: null, automatic_id: id,
      variants: [{ id, cached: true, source: 'lrclib', sync: 'word', text, presentation: { rows: {
        0: { words: [{ start_ms: 1000, end_ms: 1100, from: 0, to: 5 }] },
        1: { words: [{ start_ms: 2000, end_ms: 2200, from: 0, to: 6 }] },
      } } }] }
    if (command !== 'lyrics_edit') return null
    const r = (args as { request: Request }).request
    if (r.action === 'status') return status
    if (r.expected_revision !== status.revision) throw new Error('REVISION_CONFLICT')
    const revision = status.revision + 1
    if (r.action === 'rollback') status = { ...initial, revision }
    else if (r.action === 'save') status = { ...status, revision, locked: true, lines: r.lines }
    else status = { ...status, revision, offset_ms: r.action === 'reset' ? 0 : status.offset_ms + r.delta_ms! }
    return status
  })
  return () => ({ ...status })
}

beforeEach(() => {
  vi.mocked(invoke).mockReset()
  vi.mocked(isTauri).mockReturnValue(true)
})

describe('local lyrics revisions', () => {
  it('serializes ±100ms revisions, combines source offset exactly once, preserves real timing and survives reopen', async () => {
    const status = mockRevision()
    const open = () => {
      const scope = effectScope()
      const player = scope.run(() => useLyricsWorkspace(query,
        ref({ position_ms: 1100, user_offset_ms: 0, duration_ms: 5000 }), 'owner'))!
      player.observeTiming()
      return { scope, player }
    }
    const first = open()
    try {
      const { player } = first
      await vi.waitFor(() => expect(player.edit.eligible.value).toBe(true))
      expect(player.seekByLine(text.lines[0]!)).toBe(1200)
      const offsets: number[] = []
      first.scope.run(() => watch(player.timingOffset, value => offsets.push(value), { flush: 'sync' }))
      player.adjustTiming(1)
      player.adjustTiming(1)
      expect(player.timingOffset.value).toBe(200)
      await vi.waitFor(() => expect(player.edit.status.value?.revision).toBe(2))
      expect(offsets).toEqual([100, 200])
      expect(player.currentLine.value?.text).toBe('First')
      expect(player.seekByLine(text.lines[0]!, 1050)).toBe(1050)
      player.edit.act({ action: 'save', revision: player.edit.status.value!.revision, lines: ['Changed', 'Second'] })
      await vi.waitFor(() => expect(player.text.value?.lines[0]?.text).toBe('Changed'))
      expect(player.rows.value[0]?.words).toBeUndefined()
      expect(player.rows.value[1]?.words).toHaveLength(1)
      expect(player.text.value?.lines[0]?.timestamp_ms).toBe(1000)
      expect(text.lines[0]?.text).toBe('First')
    } finally {
      first.scope.stop()
    }
    const next = open()
    try {
      const { player } = next
      await vi.waitFor(() => expect(player.timingOffset.value).toBe(200))
      expect(player.edit.status.value?.locked).toBe(true)
      expect(player.text.value?.lines[0]?.text).toBe('Changed')
      player.adjustTiming(-1)
      player.adjustTiming(-1)
      expect(player.timingOffset.value).toBe(0)
      await vi.waitFor(() => expect(status().offset_ms).toBe(0))
      player.adjustTiming(-1)
      await vi.waitFor(() => expect(status().offset_ms).toBe(-100))
      expect(player.seekByLine(text.lines[0]!)).toBe(1300)
      player.resetTiming()
      await vi.waitFor(() => expect(status().offset_ms).toBe(0))
      expect(status().locked).toBe(true)
      player.edit.act({ action: 'rollback' })
      await vi.waitFor(() => expect(player.text.value?.lines[0]?.text).toBe('First'))
      expect(status().locked).toBe(false)
      expect(status().revision).toBe(8)
      expect(player.rows.value[0]?.words).toHaveLength(1)
    } finally {
      next.scope.stop()
    }
  })

  it('does not invoke native persistence with ephemeral lrc.red text', async () => {
    const red = `lrc_red:${'b'.repeat(64)}`
    vi.mocked(invoke).mockResolvedValue({ text, cached: false, error: null, automatic_id: red,
      variants: [{ id: red, source: 'lrc_red', cached: false, sync: 'line', text }] })
    const scope = effectScope()
    try {
      const workspace = scope.run(() => useLyricsWorkspace(query, ref({ position_ms: 0, user_offset_ms: 0 }), 'owner'))!
      workspace.observeTiming()
      await vi.waitFor(() => expect(workspace.text.value).not.toBeNull())
      workspace.adjustTiming(1)
      expect(workspace.timingOffset.value).toBe(100)
      expect(workspace.edit.eligible.value).toBe(false)
      expect(vi.mocked(invoke).mock.calls.map(call => call[0])).toEqual(['lyrics_resolve'])
    } finally {
      scope.stop()
    }
  })

  it('discards late status from a previous owner and never retries a CAS mutation', async () => {
    let release: (value: LyricsEditStatus) => void = () => {}
    const pending = new Promise<LyricsEditStatus>(resolve => { release = resolve })
    const key = ref('first owner')
    const scope = effectScope()
    try {
      vi.mocked(invoke).mockResolvedValueOnce(pending).mockResolvedValueOnce({ ...initial, revision: 2, offset_ms: -100 })
        .mockRejectedValueOnce('REVISION_CONFLICT').mockResolvedValueOnce({ ...initial, revision: 3, offset_ms: -200 })
      const edit = scope.run(() => useLyricsEdit(key, ref({ query, variantId: id, original: text }), ref(1)))!
      key.value = 'second owner'
      await vi.waitFor(() => expect(edit.offset.value).toBe(-100))
      release({ ...initial, offset_ms: 500 })
      await Promise.resolve()
      expect(edit.offset.value).toBe(-100)
      edit.act({ action: 'shift', delta_ms: 100 })
      await vi.waitFor(() => expect(edit.offset.value).toBe(-200))
      expect(edit.error.value).toBe('conflict')
      const actions = vi.mocked(invoke).mock.calls.map(call => (call[1] as { request: Request }).request.action)
      expect(actions).toEqual(['status', 'status', 'shift', 'status'])
    } finally {
      scope.stop()
    }
  })
})
