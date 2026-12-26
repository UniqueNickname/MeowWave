import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { collectionListeningContext, openCatalogSource, openExternalAudio, openManagedAudio } from '../src/shared/platform'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('collection listening context', () => {
  const id = 'a56edc81-c41c-4c7e-a5c5-c28de980176a'
  const context = collectionListeningContext('playlist', id)!

  it('only uses stable canonical collection identities', () => {
    expect(context).toEqual({ kind: 'playlist', id })
    expect(collectionListeningContext('artist', id)).toEqual({ kind: 'artist', id })
    expect(collectionListeningContext('liked', id)).toEqual({ kind: 'liked', id })
    expect(collectionListeningContext('album', '12345')).toBeUndefined()
    expect(collectionListeningContext('mix')).toBeUndefined()
  })

  it('passes the collection identity atomically with every native open', async () => {
    await openCatalogSource(id, 4, true, context)
    expect(invoke).toHaveBeenLastCalledWith('audio_open_catalog_source', { recordingId: id, generation: 4, searchUnregistered: true, context })
    await openManagedAudio(id, 5, context)
    expect(invoke).toHaveBeenLastCalledWith('audio_open_managed', { recordingId: id, generation: 5, context })
    await openExternalAudio({ provider: 'youtube', external_id: 'abcdefghijk', title: 'Track', channel: null, duration_ms: null }, 6, context)
    expect(invoke).toHaveBeenLastCalledWith('audio_open_external', { provider: 'youtube', externalId: 'abcdefghijk', title: 'Track', durationMs: null, generation: 6, context })
    await openCatalogSource(id)
    expect(invoke).toHaveBeenLastCalledWith('audio_open_catalog_source', { recordingId: id })
  })
})
