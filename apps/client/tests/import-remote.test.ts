import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { yandexItems } from '../src/features/import-collection'
import { confirmImport, connectYandex, previewImport, readYandexSaved } from '../src/shared/platform'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => false) }))

describe('remote collection import', () => {
  it('preserves metadata and stable provider identity across collections', () => {
    const track = { provider_ref: 'yandex:123', title: 'Песня', artists: ['А', 'Б'], duration_ms: 123000, available: true }
    const rows = yandexItems([track, track], 'account:likes')
    expect(rows[0]).toMatchObject({ provider_ref: 'yandex:123', title: 'Песня', artists: ['А', 'Б'], duration_ms: 123000 })
    expect(rows[0]?.line_id).not.toBe(rows[1]?.line_id)
    expect(yandexItems([track, track], 'account:likes')).toEqual(rows)
    expect(yandexItems([track], 'account:playlist')[0]?.line_id).not.toBe(rows[0]?.line_id)
  })

  it('uses native auth and existing preview and confirm commands', async () => {
    await connectYandex('test-token')
    expect(invoke).toHaveBeenLastCalledWith('yandex_music', { action: { kind: 'connect', token: 'test-token', remember: false } })
    await readYandexSaved('albums')
    expect(invoke).toHaveBeenLastCalledWith('yandex_music', { action: { kind: 'saved', collection_kind: 'albums' } })
    const items = [{ line_id: 'a', title: 'Song', artists: ['Artist'], provider_ref: 'yandex:1' }]
    await previewImport('yandex', items)
    expect(invoke).toHaveBeenLastCalledWith('import_preview', { input: { source: 'yandex', items } })
    const input = {
      preview_id: 'preview', operation_id: 'operation', playlist_id: 'playlist',
      title: 'Collection', resolutions: [], skip: [], create_missing: true, also_like: false,
    }
    await confirmImport(input)
    expect(invoke).toHaveBeenLastCalledWith('import_confirm', { input })
  })
})
