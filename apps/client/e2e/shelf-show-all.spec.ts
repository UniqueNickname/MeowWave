import { expect, test } from '@playwright/test'

for (const extra of [false, true]) {
  test(`Home only links to larger lists (extras: ${extra})`, async ({ page }, info) => {
    await page.addInitScript((extra) => {
      const artist = { id: 'fixture-artist', name: 'Fixture Artist' }
      const release = (index: number) => ({
        id: `release-${index}`, title: `Weekly release ${index}`,
        type: 'album', release_date: '2026-12-14', artists: [artist],
      })
      const items = Array.from({ length: extra ? 11 : 10 }, (_, i) => ({ position: i, release: release(i + 1) }))
      const history = (index: number) => ({ kind: 'album', id: `history-${index}`, release: { ...release(index), title: `History album ${index}` } })
      const radios = Array.from({ length: extra ? 6 : 5 }, (_, i) => ({
        id: `station-${i}`, seed_kind: 'artist', seed_id: String(i),
        title: `Station ${i + 1}`, source: 'daily', updated_at: '2026-12-16T00:00:00Z',
      }))
      const weekly = { id: '00000000-0000-4000-8000-000000000020', kind: 'weekly_releases', slot: '2026-12-18', state: 'ready' }
      const theme = { ...weekly, id: '00000000-0000-4000-8000-000000000021', kind: 'thematic', title_vars: { title_key: 'thematic.decade_2020s' } }
      const empty = { items: [], has_more: false }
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
          if (name !== 'recommendations' && name !== 'recommendation_cached') return null
          const action = args?.action as { operation?: string; kind?: string; collection_id?: string; home?: boolean; view?: string; cursor?: string }
          if (name === 'recommendation_cached') return empty
          if (action.operation === 'radios') return { ...empty, items: radios }
          if (action.operation === 'listening_collections') {
            if (action.view !== 'collections') return { ...empty, items: [history(20)] }
            if (action.cursor) return { ...empty, items: [history(11)] }
            return { items: Array.from({ length: 10 }, (_, i) => history(i + 1)), has_more: extra, next_cursor: extra ? 'second' : undefined }
          }
          if (action.operation === 'collections') return {
            ...empty, items: action.kind === 'weekly_releases' ? [weekly] : action.kind === 'thematic' ? [theme] : [],
          }
          if (action.operation === 'items' && action.collection_id === weekly.id) {
            return { ...empty, collection: weekly, items: action.home ? items.slice(0, 10) : items }
          }
          return { ...empty, collection: theme, items: [{ position: 0, recording: { id: 'fixture-recording', title: 'Fixture Track', artists: [artist], duration_ms: 180000, version_kind: 'original' } }] }
        },
      })
    }, extra)

    await page.setViewportSize({ width: 750, height: 920 })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    for (const [title, card] of [
      ['New This Week', 'Weekly release 10'], ['Radio stations', 'Station 5'], ['Recently played', 'History album 10'],
      ['Frequently played', 'History album 20'], ['Made for you', '2020s'],
    ] as const) {
      const shelf = page.getByRole('region', { name: title, exact: true })
      await expect(shelf.getByRole('button', { name: new RegExp(card) })).toBeAttached()
      await expect(shelf.getByRole('button', { name: 'Show all' })).toHaveCount(extra && !['Made for you', 'Frequently played'].includes(title) ? 1 : 0)
    }
    const weekly = page.getByRole('region', { name: 'New This Week', exact: true })
    await weekly.scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('weekly-shelf.png') })
    if (extra) {
      await weekly.getByRole('button', { name: 'Show all' }).click()
      await expect(page.getByRole('button', { name: /Weekly release 11/ })).toBeVisible()
    }
  })
}
