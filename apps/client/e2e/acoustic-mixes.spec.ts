import { expect, test } from '@playwright/test'

for (const { theme, width, locale, shelf, title } of [
  { theme: 'dark', width: 1360, locale: 'en', shelf: 'Sound-based mixes', title: 'Mix: Japanese rock' },
  { theme: 'light', width: 750, locale: 'ru', shelf: 'Миксы по звучанию', title: 'Fixture Artist: микс' },
]) {
  test(`opens a sound-based mix from Home (${theme})`, async ({ page }, info) => {
    await page.addInitScript(({ theme, locale }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      const trackId = '00000000-0000-4000-8000-000000000015'
      const collection = {
        id: '00000000-0000-4000-8000-000000000020', kind: 'acoustic',
        series_id: '00000000-0000-4000-8000-000000000023', title_vars: locale === 'en'
          ? { mix_number: 2, title_key: 'thematic.japanese_rock', preview_artists: ['Fixture Artist', 'Another Artist'], more_artists: false }
          : { mix_number: 2 },
        slot: '2026-12-18', state: 'partial', published_at: '2026-12-18T06:00:00Z',
        config_version: 'recommendations-acoustic-v1',
      }
      const recording = { id: trackId, title: 'Synthetic acoustic track', sort_key: 'fixture',
        kind: 'recording', revision: 1, duration_ms: 120_000, artists: [{ id: 'fixture-artist', name: 'Fixture Artist' }] }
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
            const action = args?.action as { operation?: string; kind?: string }
            if (action.operation === 'collections' && action.kind === 'acoustic') {
              return { items: [collection], has_more: false }
            }
            if (action.operation === 'items') {
              return { collection, items: [{ position: 0, recording_id: trackId, recording, provider_source_ids: [] }], has_more: false }
            }
            return { items: [], has_more: false }
          }
          return null
        },
      })
    }, { theme, locale })

    await page.setViewportSize({ width, height: 920 })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    await expect(page.locator('#auth-password')).toHaveCount(0)
    await expect(page.getByRole('heading', { name: shelf })).toBeVisible()
    const card = page.getByRole('button', { name: new RegExp(`^${title}(?: |$)`) })
    await expect(card).toBeVisible()
    await expect(card.getByText(locale === 'en' ? 'Fixture Artist, Another Artist' : 'Fixture Artist', { exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath(`acoustic-home-${theme}.png`) })
    await card.focus()
    await page.keyboard.press('Enter')
    await expect(page.getByRole('heading', { name: title, exact: true })).toBeVisible()
    await expect(page.getByText('Synthetic acoustic track')).toBeVisible()
    const saveLabel = locale === 'ru' ? 'Сохранить как плейлист' : 'Save as playlist'
    const save = page.getByRole('button', { name: saveLabel })
    await expect(save.locator('svg.lucide-save')).toBeVisible()
    await page.screenshot({ path: info.outputPath(`acoustic-mix-${theme}.png`) })
    await save.focus()
    await page.keyboard.press('Enter')
    const dialog = page.getByRole('dialog', { name: saveLabel })
    await expect(dialog.getByRole('textbox')).toHaveValue(title)
    await dialog.getByRole('button', { name: locale === 'ru' ? 'Отмена' : 'Cancel' }).click()
    await expect(dialog).toBeHidden()
    await expect(save).toBeFocused()
  })
}
