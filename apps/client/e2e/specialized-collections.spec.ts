import { expect, test } from '@playwright/test'

for (const { theme, width, locale, shelf, title, other, kind } of [
  { theme: 'dark', width: 1360, locale: 'en', shelf: 'Made for you', title: 'Music discoveries', other: 'Forgotten favorites', kind: 'discovery' },
  { theme: 'light', width: 750, locale: 'ru', shelf: 'Для вас', title: 'Забытые любимые', other: 'Музыкальные открытия', kind: 'forgotten' },
]) {
  test(`opens a specialized collection from Home (${theme})`, async ({ page }, info) => {
    await page.addInitScript(({ theme, locale, kind }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      const trackId = '00000000-0000-4000-8000-000000000015'
      const collection = {
        id: '00000000-0000-4000-8000-000000000020', kind,
        slot: '2026-12-18', state: 'partial', published_at: '2026-12-18T06:00:00Z',
        config_version: 'recommendations-specialized-v1',
      }
      const alternate = { ...collection, id: '00000000-0000-4000-8000-000000000023',
        kind: kind === 'discovery' ? 'forgotten' : 'discovery' }
      const recording = { id: trackId, title: 'Synthetic specialized track', sort_key: 'fixture',
        kind: 'recording', revision: 1, duration_ms: 120_000, artists: [] }
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (name === 'followed_artists' || name === 'download_queue') return []
          if (name === 'playlist_page' || name === 'catalog_page') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
          if (name === 'catalog_metadata') return { [trackId]: recording }
          if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          if (name === 'recommendations' || name === 'recommendation_cached') {
            const action = args?.action as { operation?: string; kind?: string; collection_id?: string }
            if (action.operation === 'collections' && (action.kind === 'discovery' || action.kind === 'forgotten')) {
              return { items: [action.kind === collection.kind ? collection : alternate], has_more: false }
            }
            if (action.operation === 'items') {
              return { collection: action.collection_id === collection.id ? collection : alternate, items: [{ position: 0, recording_id: trackId, recording, provider_source_ids: [] }], has_more: false }
            }
            return { items: [], has_more: false }
          }
          return null
        },
      })
    }, { theme, locale, kind })

    await page.setViewportSize({ width, height: 920 })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    await expect(page.locator('#auth-password')).toHaveCount(0)
    await expect(page.getByRole('heading', { name: shelf })).toBeVisible()
    const card = page.getByRole('button', { name: new RegExp(`^${title}(?: |$)`) })
    await expect(card).toBeVisible()
    await expect(page.getByRole('button', { name: new RegExp(`^${other}(?: |$)`) })).toBeVisible()
    await page.screenshot({ path: info.outputPath(`specialized-home-${theme}.png`) })
    await card.focus()
    await page.keyboard.press('Enter')
    await expect(page.getByRole('heading', { name: title, exact: true })).toBeVisible()
    await expect(page.getByText('Synthetic specialized track')).toBeVisible()
    await page.screenshot({ path: info.outputPath(`specialized-collection-${theme}.png`) })
  })
}
