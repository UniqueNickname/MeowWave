import { expect, test } from '@playwright/test'

const variants = [
  { route: 'history', view: 'collections', title: 'Недавние', more: 'Показать ещё', theme: 'light', locale: 'ru', width: 750 },
  { route: 'frequent', view: 'frequent', title: 'Frequently played', more: 'Show more', theme: 'dark', locale: 'en', width: 1360 },
]

for (const variant of variants) {
  test(`loads all pages of ${variant.title} without a button`, async ({ page }, info) => {
    await page.addInitScript(({ view, theme, locale }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      const item = (i: number) => ({
        id: `album-${i}`, kind: 'album',
        release: { id: `album-${i}`, title: `Fixture Album ${i}`, type: 'album', artists: [] },
      })
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (name === 'followed_artists' || name === 'download_queue') return []
          if (name === 'playlist_page' || name === 'catalog_page') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
          if (name === 'audio_control') return { generation: 1, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          if (name === 'recommendation_cached') return { items: [], has_more: false, cached: true }
          if (name !== 'recommendations') return null
          const action = args?.action as { operation?: string; view?: string; cursor?: string }
          if (action?.operation !== 'listening_collections' || action.view !== view) return { items: [], has_more: false }
          if (action.cursor === 'last') return { items: [item(20), item(21)], has_more: false }
          if (action.cursor === 'middle') return { items: Array.from({ length: 10 }, (_, i) => item(i + 11)), has_more: true, next_cursor: 'last' }
          return { items: Array.from({ length: 10 }, (_, i) => item(i + 1)), has_more: true, next_cursor: 'middle' }
        },
      })
    }, variant)

    await page.setViewportSize({ width: variant.width, height: 920 })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    const home = page.getByRole('region', { name: variant.title, exact: true })
    const more = page.getByRole('button', { name: variant.more, exact: true })
    const last = page.getByRole('button', { name: /^Fixture Album 21(?: |$)/ })
    await expect(home.getByRole('button', { name: /^Fixture Album 10(?: |$)/ })).toBeAttached()
    await expect(last).toHaveCount(0)
    await home.getByRole('button', { name: variant.locale === 'ru' ? 'Показать все' : 'Show all', exact: true }).click()
    await expect(page).toHaveURL(new RegExp(`#/${variant.route}$`))
    await expect(last).toBeAttached()
    await expect(page.getByRole('button', { name: /^Fixture Album 20(?: |$)/ })).toHaveCount(1)
    await expect(more).toHaveCount(0)
    await page.screenshot({ path: info.outputPath('history-full.png') })
  })
}
