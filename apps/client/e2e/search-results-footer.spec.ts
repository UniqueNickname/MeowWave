import { expect, test } from '@playwright/test'

const variants = [
  { locale: 'ru', width: 1360, results: 'Результаты поиска', more: 'Загрузить ещё', retry: 'Повторить', audio: 'Найти аудиофайлы', partial: 'Часть каталожных результатов недоступна.' },
  { locale: 'en', width: 850, results: 'Search results', more: 'Load more', retry: 'Retry', audio: 'Search audio files', partial: 'Some catalog results are unavailable.' },
] as const

for (const variant of variants) {
  test(`successful search with 87 tracks has no extra controls (${variant.locale})`, async ({ page }, info) => {
    const calls: { command: string; offset?: number; cursor?: string }[] = []
    await page.exposeFunction('searchFooterCall', (call: typeof calls[number]) => { calls.push(call) })
    await page.addInitScript((locale) => {
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(command: string, args?: { request?: { q?: string; offset?: number }; view?: { kind?: string }; offset?: number; cursor?: string; query?: string }) {
          if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (command === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (command === 'playlist_page') return { items: [], next_cursor: null }
          if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (command === 'followed_artists' || command === 'download_queue') return []
          if (command === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          if (command === 'catalog_page') {
            if (args?.view?.kind === 'search') await Reflect.get(window, 'searchFooterCall')({ command, cursor: args.cursor })
            return { items: [], next_cursor: args?.view?.kind === 'search' ? 'search-cursor' : null }
          }
          if (command === 'catalog_discovery') {
            await Reflect.get(window, 'searchFooterCall')({ command, offset: args?.request?.offset })
            if (args?.request?.q === 'Unavailable fixture') return { artists: [], albums: [], tracks: [], partial: true, next_offset: null }
            const artist = { id: '123', name: 'Search fixture artist', artwork: null }
            const album = { id: '456', title: 'Search fixture album', artist, artwork: null, release_type: 'album' }
            const tracks = Array.from({ length: 87 }, (_, index) => ({ id: String(1000 + index), title: `Fixture track ${index + 1}`, artist, album, duration_ms: 93000 }))
            return { artists: [artist], albums: [album], tracks, partial: true, next_offset: 87 }
          }
          if (command === 'metadata_search') {
            await Reflect.get(window, 'searchFooterCall')({ command, offset: args?.offset })
            const recordings = args?.query === 'Unavailable fixture' ? [] : Array.from({ length: 25 }, (_, index) => ({
              id: `metadata-${index}`, title: `Fixture track ${index + 1}`, length: 93000, disambiguation: '',
              'artist-credit': [{ name: 'Search fixture artist' }], releases: [],
            }))
            return { data: { recordings, count: 100 }, stale: true }
          }
          if (command === 'search_music') await Reflect.get(window, 'searchFooterCall')({ command })
          return null
        },
      })
    }, variant.locale)
    await page.setViewportSize({ width: variant.width, height: 900 })
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    await page.locator('#catalog-query').fill('Search fixture')
    await page.locator('#catalog-query').press('Enter')
    const region = page.getByRole('region', { name: variant.results })
    await expect(region.getByRole('button', { name: /^Search fixture artist/ })).toBeVisible()
    await expect(region.getByRole('button', { name: /^Search fixture album/ })).toBeVisible()
    await expect(region.locator('[data-discovery-track]')).toHaveCount(87)
    for (const tab of ['all', 'artist', 'release', 'recording', 'all']) {
      await page.locator(`[data-catalog-filter=${tab}]`).click()
      await expect(region).toHaveAttribute('aria-busy', 'false')
      await expect(region.getByRole('button', { name: variant.more, exact: true })).toHaveCount(0)
      await expect(region.getByRole('button', { name: variant.retry, exact: true })).toHaveCount(0)
      await expect(region.getByRole('button', { name: variant.audio, exact: true })).toHaveCount(0)
      await expect(region.getByText(variant.partial)).toHaveCount(0)
    }
    await region.locator('[data-discovery-track]').last().scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('search-results-bottom.png') })
    expect(calls.every(call => !call.cursor && !call.offset && call.command !== 'search_music')).toBe(true)

    await page.locator('#catalog-query').fill('Unavailable fixture')
    await page.locator('#catalog-query').press('Enter')
    await expect(region.getByRole('button', { name: variant.retry, exact: true })).toBeVisible()
    await expect(region.getByRole('button', { name: variant.more, exact: true })).toHaveCount(0)
  })
}
