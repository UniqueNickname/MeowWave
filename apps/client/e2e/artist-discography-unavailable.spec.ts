import { expect, test } from '@playwright/test'

for (const scenario of [
  { hasAlbums: true, theme: 'dark', locale: 'ru', width: 1360 },
  { hasAlbums: false, theme: 'light', locale: 'en', width: 750 },
]) {
  test(`artist discovery failure with ${scenario.hasAlbums ? 'visible albums' : 'no content'}`, async ({ page }, info) => {
    await page.setViewportSize({ width: scenario.width, height: 850 })
    await page.addInitScript(({ hasAlbums, theme, locale }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      const artist = { id: 'local-artist', discovery_id: '18', name: 'Fixture Artist' }
      const release = { id: 'local-album', title: 'Saved fixture album', type: 'album', release_date: '2025', artists: [artist] }
      const base = { items: [], next_cursor: null, cached: false }
      let requests = 0
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return { status: 'active', username: 'Listener', id: 'demo', role: 'user', version: 1 }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'first', items: [] }
          if (name === 'playlist_page') return base
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          if (name === 'catalog_page') {
            const view = args?.view as { kind?: string; filter?: string; id?: string }
            if (hasAlbums && view.kind === 'search' && view.filter === 'artist') return { ...base, items: [{ kind: 'artist', artist }] }
            if (hasAlbums && view.kind === 'artist' && view.id === artist.id) return { ...base, items: [{ kind: 'release', release }] }
            return base
          }
          if (name === 'catalog_discovery') {
            const request = args?.request as { scope?: string }
            if (request.scope === 'artist' && ++requests === 1) throw new Error('Synthetic discovery failure')
            return { artists: [], albums: [], tracks: [], partial: false, next_offset: null }
          }
          return null
        },
        transformCallback() { return 0 },
      })
    }, scenario)
    await page.goto('/#/discovery/artist/18?title=Fixture%20Artist')
    const login = page.locator('#auth-username')
    if (await login.isVisible()) {
      await login.fill('Listener')
      await page.locator('#auth-password').fill('synthetic fixture')
      await page.locator('#auth-password').press('Enter')
    }

    const retry = page.getByRole('button', { name: scenario.locale === 'ru' ? 'Повторить' : 'Retry', exact: true })
    await expect(retry).toBeVisible()
    if (scenario.hasAlbums) {
      const album = page.getByText('Saved fixture album', { exact: true })
      await expect(album).toBeVisible()
      await expect(page.getByText('Пока нечего показать', { exact: true })).toHaveCount(0)
      await expect(page.getByText('Часть каталожных результатов недоступна.', { exact: true })).toBeVisible()
      await retry.scrollIntoViewIfNeeded()
      await page.screenshot({ path: info.outputPath('artist-partial-discography.png') })
      await retry.click()
      await expect(retry).toHaveCount(0)
      await expect(page.getByText('В общем каталоге пока нет треков.', { exact: true })).toHaveCount(0)
      await expect(album).toBeVisible()
    } else {
      await expect(page.getByText('Nothing to show right now', { exact: true })).toBeVisible()
      await page.screenshot({ path: info.outputPath('artist-unavailable.png') })
    }
  })
}
