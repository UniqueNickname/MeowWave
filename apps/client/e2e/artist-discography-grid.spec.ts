import { expect, test } from '@playwright/test'

test('artist discography paginates both panel widths and filters all loaded releases', async ({ page }, info) => {
  await page.setViewportSize({ width: 1866, height: 900 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'en')
    localStorage.setItem('meowwave.theme', 'dark')
    const artist = { id: '11111111-1111-4111-8111-111111111111', name: 'Fixture Artist', artwork: null, release_count: 126 }
    const albums = Array.from({ length: 126 }, (_, index) => ({
      id: String(index + 200),
      title: `Release ${String(index + 1).padStart(3, '0')}`,
      artist, artwork: null,
      release_type: index % 2 === 0 ? 'album' : 'single',
      release_date: `${2025 - Math.floor(index / 12)}-${String(12 - index % 12).padStart(2, '0')}-01`,
    }))
    const offsets: number[] = []
    Reflect.set(window, 'fixtureOffsets', offsets)
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, unknown>) {
        if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
        if (name === 'auth_connect' || name === 'auth_profile') return { status: 'active', username: 'Listener', id: 'fixture', role: 'user', version: 1 }
        if (name === 'catalog_artist_profile') return artist
        if (name === 'catalog_page' || name === 'playlist_page') return { items: [], next_cursor: null, cached: false }
        if (name === 'catalog_discovery') {
          const request = args?.request as { scope?: string; offset?: number }
          const offset = request.offset ?? 0
          offsets.push(offset)
          return { artists: [artist], albums: albums.slice(offset, offset + 80), tracks: [], partial: false, next_offset: offset === 0 ? 80 : null }
        }
        if (name === 'artist_release_visibility') return { release_visibility_ids: Object.fromEntries(albums.map(album => [album.id, album.id])), hidden_releases: [] }
        if (name === 'download_inventory_snapshot') return { revision: 'none', items: [] }
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
        if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
        return null
      },
      transformCallback() { return 0 },
    })
  })
  await page.goto('/#/artist/11111111-1111-4111-8111-111111111111?title=Fixture%20Artist')
  const expandLibrary = page.getByRole('button', { name: 'Expand your library' })
  if (await expandLibrary.isVisible()) await expandLibrary.click()
  const grid = page.locator('[data-discography-grid]')
  const cards = grid.locator('[data-release-group]')
  await expect(page.locator('#artist-discography-tab')).toHaveAttribute('aria-selected', 'true')
  await expect(cards).toHaveCount(18)
  await expect(cards.first()).toContainText('Release 001')
  await page.screenshot({ path: info.outputPath('discography-wide.png') })
  await page.locator('[data-discography-page="2"]').click()
  await expect(cards.first()).toContainText('Release 019')
  await page.locator('#toggle-playback-panel').click()
  await expect(page.locator('#playback-panel')).toBeVisible()
  await expect(cards).toHaveCount(12)
  await page.screenshot({ path: info.outputPath('discography-queue.png') })
  await page.locator('#discography-more').click()
  await expect(page.locator('#discography-more')).toHaveCount(0)
  await expect(page.getByRole('status').filter({ hasText: '126 loaded releases' })).toBeVisible()
  await page.locator('[data-discography-filter="artistSingles"]').click()
  await expect(cards.first()).toContainText('Release 002')
  await expect(grid.locator('[data-release-group="artistAlbums"]')).toHaveCount(0)
  await page.locator('#discography-search').fill('126')
  await expect(cards).toHaveCount(1)
  await expect(cards.first()).toContainText('Release 126')
  await page.locator('#discography-search').fill('')
  await page.locator('#discography-sort').click()
  await page.getByRole('option', { name: 'Oldest first' }).click()
  await expect(cards.first()).toContainText('Release 126')
  await page.locator('#artist-popular-tab').click()
  await expect(page.getByText('No popular tracks available.')).toBeVisible()
  await page.locator('#artist-discography-tab').click()
  await expect(cards.first()).toContainText('Release 126')
  expect(await page.evaluate(() => Reflect.get(window, 'fixtureOffsets'))).toEqual([0, 80])
})
