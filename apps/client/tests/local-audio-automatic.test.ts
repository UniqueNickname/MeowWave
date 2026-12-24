import type { AudioReviewDraft } from '../src/shared/platform'
import type { AudioMatch } from '../src/widgets/import-panel/model/localAudioMatching'
import { invoke } from '@tauri-apps/api/core'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope, ref } from 'vue'
import { useLocalAudioAutomatic } from '../src/widgets/import-panel/model/useLocalAudioAutomatic'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

const canonical = 'b8b1ec13-df83-4ed4-9aab-f5bcd323a187'
const scopes: ReturnType<typeof effectScope>[] = []
const match: AudioMatch = { state: 'unique', candidates: [{
  id: canonical, kind: 'canonical', title: 'Song', artists: ['Artist'], duration: 120000, evidence: 'mbid',
}] }

function fixture(matches = new Map<number, AudioMatch>(), run = vi.fn(async () => true)) {
  const scope = effectScope()
  scopes.push(scope)
  const stop = vi.fn()
  const enqueue = vi.fn(async () => true)
  const model = scope.run(() => useLocalAudioAutomatic(ref('scan'), matches, run, stop, enqueue))!
  return { ...model, stop, enqueue, run }
}

beforeEach(() => {
  vi.mocked(invoke).mockReset()
  let draft: AudioReviewDraft = { revision: 0, origin: null, confirmed: null, decisions: {} }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_metadata_lookup') return { providers: [], ai_enabled: true }
    const request = (args as { request: { operation: string; revision?: number; edit?: { kind: string; choices?: { index: number; choice: { recording_id: string; title: string } }[] } } }).request
    if (request.operation === 'review_edit') {
      expect(request.revision).toBe(draft.revision)
      if (request.edit?.kind === 'accept') {
        for (const { index, choice } of request.edit.choices!)
          draft.decisions[index] = { origin: { kind: 'batch' }, excluded: false, choice }
      }
      if (request.edit?.kind === 'confirm')
        draft = { ...draft, confirmed: [{ index: 0, recording_id: canonical, declared_origin: null }] }
      draft.revision++
    }
    return { kind: 'review', draft, rows: ['ready'] }
  })
})
afterEach(() => { for (const scope of scopes.splice(0)) scope.stop() })

describe('automatic local audio flow', () => {
  it('does not copy before an explicit start and confirms the verified native choice once', async () => {
    const flow = fixture(new Map([[0, match]]))
    await vi.waitFor(() => expect(flow.enabled.value).toBe(true))
    expect(flow.run).not.toHaveBeenCalled()
    expect(flow.enqueue).not.toHaveBeenCalled()
    await flow.start()
    expect(flow.enqueue).toHaveBeenCalledExactlyOnceWith({ id: 'scan', revision: 2, offer_to_storage: false })
    expect(flow.phase.value).toBe('idle')
  })

  it('reports an import queue failure and does not lose the prepared draft', async () => {
    const flow = fixture(new Map([[0, match]]))
    flow.enqueue.mockResolvedValue(false)
    await vi.waitFor(() => expect(flow.enabled.value).toBe(true))
    await flow.start()
    expect(flow.phase.value).toBe('error')
    flow.enqueue.mockResolvedValue(true)
    await flow.start()
    expect(flow.phase.value).toBe('idle')
    expect(flow.run).toHaveBeenCalledOnce()
  })

  it('reports no verified matches without freezing or starting an empty queue', async () => {
    const flow = fixture(new Map([[0, { state: 'ambiguous', candidates: match.candidates }]]))
    await vi.waitFor(() => expect(flow.enabled.value).toBe(true))
    await flow.start()
    expect(flow.phase.value).toBe('noMatches')
    expect(flow.enqueue).not.toHaveBeenCalled()
    expect(vi.mocked(invoke).mock.calls.some(([, args]) => (args as { request?: { operation: string } })?.request?.operation === 'review_edit')).toBe(false)
  })

  it('does not enqueue after pause even if a pending analysis returns', async () => {
    let finish!: (value: boolean) => void
    const flow = fixture(new Map([[0, match]]), vi.fn(() => new Promise<boolean>(resolve => { finish = resolve })))
    await vi.waitFor(() => expect(flow.enabled.value).toBe(true))
    const work = flow.start()
    await vi.waitFor(() => expect(flow.run).toHaveBeenCalled())
    flow.pause()
    finish(true)
    await work
    expect(flow.stop).toHaveBeenCalledOnce()
    expect(flow.phase.value).toBe('paused')
    expect(flow.enqueue).not.toHaveBeenCalled()
  })
})
