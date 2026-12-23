import { expect, test } from '@playwright/test'

const original = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGN8fOA/AwMDEwMDAwMDAwAfpgKmXOGySgAAAABJRU5ErkJggg=='
const enhanced = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAD0lEQVR4nGNgYPgPRmAKABf2A/1+6zfzAAAAAElFTkSuQmCC'

test('playlist snapshot refresh never flashes the static wallpaper after its ready background', async ({ page }, info) => {
  await page.setViewportSize({ width: 1866, height: 900 })
  await page.addInitScript(({ original, enhanced }) => {
    localStorage.setItem('meowwave.locale', 'en')
    const id = '00000000-0000-4000-8000-000000000012'
    const recording = { id: 'track-a', title: 'Fixture track', artists: [{ id: 'artist', name: 'Artist' }], duration_ms: 120000 }
    const listing = { id, title: 'Fixture Playlist', revision: 1, item_count: 1, cover: 'auto', cover_tracks: [recording.id] }
    const snapshot = { ...listing, revision: 2, cover_tracks: [recording.id, 'track-b'] }
    let detailRead = false
    let releaseRefresh = () => {}
    const refreshGate = new Promise<void>((resolve) => { releaseRefresh = resolve })
    Reflect.set(window, 'backgroundRequests', 0)
    Reflect.set(window, 'releasePlaylistRefresh', () => { detailRead = true; releaseRefresh() })
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(command: string, args?: Record<string, unknown>) {
        if (command === 'native_runtime') return { platform: 'windows', version: '0.1' }
        if (command === 'auth_connect' || command === 'auth_profile') return { status: 'active', username: 'Listener', id: 'fixture', role: 'user', version: 1 }
        if (command === 'playlist_page') return { items: [listing], next_cursor: null }
        if (command === 'playlist_items') {
          if (!args?.localOnly) {
            await refreshGate
          }
          return { playlist: args?.localOnly ? listing : snapshot, items: [{ id: 'item', recording, recording_id: recording.id, position: 0 }], cached: Boolean(args?.localOnly), next_cursor: null }
        }
        if (command === 'catalog_artwork') {
          if (detailRead) await new Promise(resolve => setTimeout(resolve, 600))
          return original
        }
        if (command === 'ambient_background_variant') {
          Reflect.set(window, 'backgroundRequests', Reflect.get(window, 'backgroundRequests') + 1)
          return enhanced
        }
        if (command === 'catalog_page' || command === 'recommendations') return { items: [], next_cursor: null }
        if (command === 'followed_artists' || command === 'saved_albums' || command === 'download_queue') return []
        if (command === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
        if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
        return null
      },
      transformCallback() { return 0 },
    })
  }, { original, enhanced })
  await page.goto('/')
  const expand = page.getByRole('button', { name: 'Expand your library' })
  if (await expand.isVisible()) await expand.click()
  const background = page.locator('[data-ambient-background] img')
  await expect(background.last()).toHaveAttribute('src', /ambient-aurora/)
  await page.locator('#media-library [title="Fixture Playlist"]').click()
  await expect(background.last()).toHaveAttribute('src', enhanced)
  await expect(background).toHaveCount(1)
  await page.evaluate(() => {
    const root = document.querySelector('[data-ambient-background]')!
    const observed: string[] = []
    const observer = new MutationObserver(mutations => {
      for (const mutation of mutations) {
        for (const node of mutation.addedNodes) if (node instanceof HTMLImageElement) observed.push(node.getAttribute('src') ?? '')
      }
    })
    observer.observe(root, { childList: true })
    Reflect.set(window, 'observedBackgrounds', observed)
    Reflect.set(window, 'stopBackgroundObserver', () => observer.disconnect())
    Reflect.get(window, 'releasePlaylistRefresh')()
  })
  await expect(page.locator('[data-track-row]')).toHaveCount(1)
  await expect.poll(() => page.evaluate(() => Reflect.get(window, 'backgroundRequests'))).toBeGreaterThan(1)
  await expect(background.last()).toHaveAttribute('src', enhanced)
  await expect(background).toHaveCount(1)
  expect(await page.evaluate(() => Reflect.get(window, 'observedBackgrounds'))).not.toContainEqual(expect.stringMatching(/ambient-aurora/))
  await page.screenshot({ path: info.outputPath('stable-playlist-background.png'), animations: 'disabled' })
  await page.evaluate(() => Reflect.get(window, 'stopBackgroundObserver')())
  await page.locator('#catalog-search').getByRole('button', { name: 'Home', exact: true }).click()
  await expect(background.last()).toHaveAttribute('src', /ambient-aurora/)
})
