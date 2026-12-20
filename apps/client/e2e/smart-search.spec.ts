import { expect, test } from '@playwright/test'

for (const scenario of [{ theme: 'dark', locale: 'en', width: 1360 }, { theme: 'light', locale: 'ru', width: 520 }]) {
  test(`a correction is offered without rewriting the query (${scenario.locale})`, async ({ page }, info) => {
    await page.setViewportSize({ width: scenario.width, height: 900 })
    await page.addInitScript(({ theme, locale }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      const requested: string[] = []
      Reflect.set(window, 'smartSearchRequests', requested)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return { status: 'active', username: 'Listener', id: 'demo', role: 'user', version: 1 }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'first', items: [] }
          if (name === 'catalog_page') {
            const view = args?.view as { kind?: string; query?: string } | undefined
            return { items: [], next_cursor: null, cached: false, suggested_query: view?.query === 'Nirvna' ? 'Nirvana' : undefined }
          }
          if (name === 'catalog_discovery') {
            const query = (args?.request as { q?: string })?.q
            if (query) requested.push(query)
            return { artists: query === 'Nirvana' ? [{ id: '18', name: 'Nirvana', artwork: null }] : [], albums: [], tracks: [], partial: false, next_offset: null }
          }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          return null
        },
        transformCallback() { return 0 },
      })
    }, scenario)
    await page.goto('/#/search?q=Nirvna')
    const suggestion = page.getByRole('button', { name: scenario.locale === 'ru' ? 'Возможно, вы искали: Nirvana' : 'Did you mean Nirvana?' })
    await expect(suggestion).toBeVisible()
    await expect(page).toHaveURL(/q=Nirvna/)
    const queries = () => page.evaluate(() => Reflect.get(window, 'smartSearchRequests') as string[])
    expect(await queries()).not.toContain('Nirvana')
    await page.screenshot({ path: info.outputPath('smart-search-preview.png') })
    await suggestion.focus()
    await page.keyboard.press('Enter')
    await expect(page).toHaveURL(/q=Nirvana/)
    await expect(page.getByText('Nirvana', { exact: true })).toBeVisible()
    await expect(suggestion).toHaveCount(0)
  })
}
