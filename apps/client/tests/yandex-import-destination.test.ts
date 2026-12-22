import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { createApp } from 'vue'
import { createAppI18n } from '../src/shared/i18n'
import YandexImportPanel from '../src/widgets/import-panel/ui/YandexImportPanel.vue'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

describe('yandex import destination', () => {
  it.each([false, true])('imports liked tracks into a playlist with optional main likes: %s', async (alsoLike) => {
    vi.mocked(invoke).mockReset()
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'yandex_music' && args && 'action' in args) {
        const action = args.action as { kind: string; collection_id?: string }
        if (action.kind === 'status') return { login: 'Listener', device_login: true, remember_supported: true, open_browser_supported: true }
        if (action.kind === 'collections') return { collections: [{ id: 'likes', title: 'Liked tracks', count: null }, { id: 'wave', title: 'My Wave', count: null }, { id: '123', title: 'Road trip', count: 42 }] }
        if (action.kind === 'tracks') return { title: 'Liked tracks', tracks: [{ provider_ref: 'yandex:1', title: 'Song', artists: ['Artist'], duration_ms: 123000, available: true }], omitted: 0 }
      }
      if (command === 'import_preview') return {
        preview: {
          id: 'preview',
          counts: { exact: 1, probable: 0, unmatched: 0, duplicate: 0, unavailable: 0 },
          items: [{ line_id: 'line', state: 'exact', payload: { title: 'Song', artists: ['Artist'], duration_ms: 123000 }, recording: { id: 'recording', title: 'Song', artists: [{ id: 'artist', name: 'Artist' }], duration_ms: 123000, version_kind: 'original' }, candidates: [] }],
        },
      }
      if (command === 'import_yandex_analyze') {
        const input = (args as { input?: object } | undefined)?.input
        return input && 'track' in input ? { choice: null } : { done: true }
      }
      if (command === 'import_confirm') {
        const input = (args as {input:{retry_yandex?: boolean}}).input
        return { preview_id:'preview', imported: input.retry_yandex ? [{line_id:'line',recording_id:'recording'}] : [],
          unresolved: [], skipped: input.retry_yandex ? [] : ['line'], playlist: { id: 'playlist' } }
      }
      return null
    })
    const host = document.createElement('div')
    document.body.append(host)
    const app = createApp(YandexImportPanel).use(createAppI18n('en'))
    app.mount(host)
    const button = (label: string, root: ParentNode = host) => [...root.querySelectorAll('button')].find(item => item.textContent?.trim() === label)
    try {
      await vi.waitFor(() => expect(host.textContent).toContain('Road trip'))
      expect(host.textContent).toContain('Tracks: 42')
      const likes = [...host.querySelectorAll('article')].find(item => item.querySelector('h3')?.textContent?.trim() === 'Liked tracks')!
      button('Preview collection', likes)!.click()
      await vi.waitFor(() => expect(host.querySelector<HTMLInputElement>('#import-confirm-title')?.value).toBe('Liked tracks — Yandex Music'))
      expect(invoke).toHaveBeenCalledWith('yandex_music', { action: { kind: 'tracks', collection_id: 'likes' } })
      const toggle = host.querySelector<HTMLButtonElement>('#import-also-like')!
      expect(toggle.getAttribute('aria-checked')).toBe('false')
      if (alsoLike)
        toggle.click()
      button('Import playlist')!.click()
      await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('import_confirm', {
        input: expect.objectContaining({ title: 'Liked tracks — Yandex Music', playlist_id: expect.any(String), also_like: alsoLike }),
      }))
      expect(button('Import playlist')).toBeUndefined()
      expect(host.textContent).not.toContain('Needs review')
    }
    finally {
      app.unmount()
      host.remove()
    }
  })
})
