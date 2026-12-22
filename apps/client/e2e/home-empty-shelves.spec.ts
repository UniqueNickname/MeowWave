import { expect, test } from '@playwright/test'

for (const fixture of [
  { locale: 'ru', width: 530, state: 'stale', weekly: 'Новинки недели', radio: 'Радиостанции', daily: 'Микс дня', acoustic: 'Миксы по звучанию', specialized: 'Для вас', thematic: 'Подборки для вас', recent: 'Недавние', frequent: 'Часто слушаете', liked: 'Понравившиеся треки' },
  { locale: 'en', width: 1360, state: 'ready', weekly: 'New This Week', radio: 'Radio stations', daily: 'Daily Mix', acoustic: 'Sound-based mixes', specialized: 'Made for you', thematic: 'Made for you', recent: 'Recently played', frequent: 'Frequently played', liked: 'Liked tracks' },
]) {
  test(`home hides empty recommendation shelves (${fixture.locale}, ${fixture.state})`, async ({ page }, info) => {
    let finish!: () => void
    const gate = new Promise<void>(resolve => { finish = resolve })
    await page.exposeFunction('finishWeeklyFixture', () => gate)
    await page.addInitScript(({ locale, state }) => {
      localStorage.setItem('meowwave.locale', locale)
      const empty = { items: [], has_more: false }
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (name === 'followed_artists' || name === 'download_queue' || name === 'saved_albums') return []
          if (name === 'playlist_page' || name === 'catalog_page') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
          if (name === 'audio_control') return { generation: 1, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          if (name === 'recommendation_cached') return { ...empty, cached: true }
          if (name !== 'recommendations') return null
          const action = args?.action as { operation?: string; kind?: string; collection_id?: string }
          if (action.operation === 'collections') {
            if (action.kind === 'weekly_releases') await Reflect.get(window, 'finishWeeklyFixture')()
            return { ...empty, items: [{
              id: action.kind, kind: action.kind, state: action.kind === 'weekly_releases' ? state : 'ready',
              slot: '2026-12-22', published_at: '2026-12-22T05:00:00Z', series_id: action.kind === 'acoustic' ? 'acoustic/1' : undefined,
              title_vars: { title_key: 'thematic.decade_2020s' },
            }] }
          }
          return empty
        },
        transformCallback() { return 0 },
      })
    }, fixture)
    await page.setViewportSize({ width: fixture.width, height: 900 })
    await page.goto('/')
    const weekly = page.getByRole('region', { name: fixture.weekly, exact: true })
    await expect(weekly).toBeVisible()
    finish()
    await expect(weekly).toHaveCount(0)
    for (const title of [fixture.radio, fixture.acoustic, fixture.specialized, fixture.thematic, fixture.recent, fixture.frequent]) {
      await expect(page.getByRole('region', { name: title, exact: true })).toHaveCount(0)
    }
    await expect(page.getByText(fixture.daily, { exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: new RegExp(fixture.liked) }).first()).toBeVisible()
    await page.screenshot({ path: info.outputPath('empty-home.png') })
  })
}
