import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { effectScope } from 'vue'
import { useCatalog } from '../src/pages/workspace/model/useCatalog'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('restarts stale cached catalog pagination without retaining stale rows', async () => {
  const row = (id: string) => ({ kind: 'recording', recording: { id, title: id, artists: [], duration_ms: 1000, version_kind: 'unknown' } })
  let changed = false
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command !== 'catalog_page') return null
    if ((args as { cursor: string | null }).cursor) {
      changed = true
      // eslint-disable-next-line prefer-promise-reject-errors -- IPC rejects with a serialized code.
      return Promise.reject('SYNC_CONFLICT')
    }
    return changed ? { items: [row('latest')], next_cursor: null, cached: true }
      : { items: [row('old')], next_cursor: 'catalog-cache:old', cached: true }
  })
  const scope = effectScope()
  try {
    const catalog = scope.run(() => useCatalog(() => {}, async () => {}))!
    catalog.show({ kind: 'search', query: 'fixture' })
    await vi.waitFor(() => {
      expect(catalog.items.value).toEqual([row('old')])
      expect(catalog.refreshing.value).toBe(false)
    })
    await catalog.load()
    await vi.waitFor(() => expect(catalog.items.value).toEqual([row('latest')]))
    expect(catalog.cursor.value).toBeNull()
    expect(catalog.error.value).toBeUndefined()
  } finally {
    scope.stop()
  }
})
