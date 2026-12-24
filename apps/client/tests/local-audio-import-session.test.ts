import { invoke } from '@tauri-apps/api/core'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createLocalAudioImportManager } from '../src/widgets/import-panel/model/localAudioImportSession'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

const calls = () => vi.mocked(invoke).mock.calls
  .filter(([name]) => name === 'local_audio_scan')
  .map(([, args]) => (args as { request: { operation: string; id?: string } }).request)

const manager = createLocalAudioImportManager()

beforeEach(() => {
  vi.mocked(invoke).mockReset()
  manager.setProfile('server/first')
  vi.mocked(invoke).mockImplementation(async (name, args) => {
    if (name === 'import_metadata_lookup') return { providers: [], ai_enabled: true }
    const request = (args as { request: { operation: string } }).request
    if (request.operation === 'import_status') return { kind: 'import_status', job: null }
    if (request.operation === 'resume') return { kind: 'cancelled' }
    if (request.operation === 'pick') return { kind: 'started', id: 'selection' }
    if (request.operation === 'page') return { kind: 'page', offset: 0, items: [], total: 0, end: null }
    return { kind: 'stopped' }
  })
})
afterEach(() => manager.setProfile(null))

describe('profile-owned local audio import', () => {
  it('initializes lazily, keeps exactly one session, and cancels only on profile change', async () => {
    expect(calls()).toEqual([])
    manager.source.value = 'local'
    const initial = manager.getSession()
    await initial.scan.pick('folders')
    expect(initial.scan.working.value).toBe(true)
    manager.source.value = 'file'
    manager.setProfile('server/first')
    manager.source.value = 'local'
    expect(manager.getSession()).toBe(initial)
    expect(calls().filter(call => call.operation === 'cancel')).toHaveLength(0)
    manager.setProfile('different-server/first')
    expect(manager.source.value).toBe('yandex')
    expect(calls().filter(call => call.operation === 'cancel')).toEqual([{ operation: 'cancel', id: 'selection' }])
    const replacement = manager.getSession()
    expect(replacement).not.toBe(initial)
    expect(replacement.scan.id.value).toBeUndefined()
    expect(replacement.matching.matches.size).toBe(0)
    expect(replacement.automatic.storage.value).toBe(false)
  })

  it('ignores a late review response after logout and never starts a copy for the previous profile', async () => {
    let finish!: (value: unknown) => void
    vi.mocked(invoke).mockImplementation(async (name, args) => {
      if (name === 'import_metadata_lookup') return { ai_enabled: true, providers: [] }
      const request = (args as { request: { operation: string } }).request
      if (request.operation === 'import_status') return { kind: 'import_status', job: null }
      if (request.operation === 'resume') return { kind: 'started', id: 'selection' }
      if (request.operation === 'page') return { kind: 'page', offset: 0, items: [], total: 1, end: 'completed' }
      if (request.operation === 'review') return new Promise(resolve => { finish = resolve })
      return { kind: 'stopped' }
    })
    const session = manager.getSession()
    await vi.waitFor(() => expect(session.automatic.enabled.value).toBe(true))
    const analysis = session.automatic.start()
    await vi.waitFor(() => expect(finish).toBeTypeOf('function'))
    manager.setProfile(null)
    finish({ kind: 'review', draft: { revision: 1, confirmed: [{ index: 0, recording_id: 'fixture' }] } })
    await analysis
    expect(calls().filter(call => call.operation === 'start_import')).toHaveLength(0)
    expect(() => manager.getSession()).toThrow('active profile')
  })
})
