import { expect, test } from '@playwright/test'

test('switches the device snapshot and browses without server reads or unresolved actions', async ({ page }, info) => {
  const rejected: string[] = []
  await page.exposeFunction('externalCall', (name: string) => rejected.push(name))
  let showAlbums!: () => void
  const albumsReady = new Promise<void>((resolve) => { showAlbums = resolve })
  await page.exposeFunction('awaitDownloadedAlbums', () => albumsReady)
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.theme', 'dark')
    const ready = {
      state: 'ready', path: 'D:\\Caches\\MeowWave\\Catalog\\offline-snapshot.sqlite',
      bytes: 4 * 2 ** 30, version: 1, generation: 'a'.repeat(64), can_restore: false,
    }
    const disabled = { state: 'disabled', path: null, bytes: null, version: null, generation: null, can_restore: true }
    let status: typeof ready | typeof disabled = disabled
    let attempts = 0
    const artist = { entity: 'artist', external_id: 'AAAAAAAAAAAAAAAAAAAAA1', title: 'Offline Artist', artist: null, album: null, duration_ms: null }
    const album = { entity: 'release', external_id: 'BBBBBBBBBBBBBBBBBBBBB1', title: 'Offline Release', artist: null, album: null, duration_ms: null }
    const track = { entity: 'recording', external_id: 'CCCCCCCCCCCCCCCCCCCCC1', title: 'Offline Track', artist: artist.title, album: album.title, duration_ms: 60000 }
    const sameName = { ...artist, external_id: 'AAAAAAAAAAAAAAAAAAAAA2' }
    const prefix = { ...artist, title: 'Offline Artist Tribute', external_id: 'AAAAAAAAAAAAAAAAAAAAA3' }
    const saved = {
      id: 'saved-canonical-release', title: 'Saved with cover', type: 'album', discovery_id: '555',
      artists: [{ id: 'canonical-artist', name: artist.title, discovery_id: '123' }],
      discovery_artwork: 'https://cdn-images.dzcdn.net/images/cover/fixture/250x250.jpg',
    }
    const artwork = 'data:image/gif;base64,R0lGODlhAQABAIAAAJZkVAAAACH5BAAAAAAALAAAAAABAAEAAAICRAEAOw=='
    const savedArtist = { id: 'canonical-artist', name: artist.title, discovery_id: '123', artwork: 'https://cdn-images.dzcdn.net/images/artist/fixture/250x250.jpg' }
    const wrap = (entry: object) => ({ kind: 'catalog_only', entry })
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, unknown>) {
        if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
        if (name === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
        if (name === 'device_catalog_status') return status
        if (name === 'device_catalog_change') {
          if (args?.change === 'choose' && attempts++ > 0) throw new Error('CATALOG_SNAPSHOT_INCOMPATIBLE')
          status = args?.change === 'disconnect' ? disabled : ready
          return status
        }
        if (['catalog_discovery', 'metadata_search', 'resolve_local_recording', 'audio_open_catalog'].includes(name)) {
          await Reflect.get(window, 'externalCall')(name)
          throw new Error('SERVER_UNREACHABLE')
        }
        if (name === 'discovery_artwork') {
          if (String(args?.url).includes('/cover/') && args?.localOnly !== true) {
            throw new Error('Saved release artwork must use the cache')
          }
          return artwork
        }
        if (name === 'playlist_page') return { items: [], next_cursor: null }
        if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
        if (name === 'followed_artists') return [savedArtist]
        if (name === 'download_queue') return []
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (name === 'catalog_page') {
          const view = args?.view as { kind: string; scope?: string; query?: string; id?: string }
          if (view.kind === 'offline_artist_albums' && args?.localOnly) {
            await Reflect.get(window, 'awaitDownloadedAlbums')()
            return {
              cached: true, next_cursor: null, items: [
                { kind: 'release', release: saved },
                { kind: 'release', release: { ...saved, id: 'second-download', title: 'Other downloaded album' } },
                { kind: 'release', release: { ...saved, id: 'other', title: 'Unrelated cover', artists: [{ id: 'other-artist', discovery_id: '876' }] } },
              ],
            }
          }
          if (view.kind !== 'local_entity' && view.kind !== 'search') return { items: [], next_cursor: null, cached: true }
          if (!args?.localOnly) {
            await Reflect.get(window, 'externalCall')(name)
            throw new Error('SERVER_UNREACHABLE')
          }
          const base = { cached: true, device_snapshot: true, snapshot_status: 'ready', next_cursor: null }
          if (view.kind === 'search') return { ...base, items: [wrap(artist), wrap(sameName), wrap(prefix)] }
          if (view.scope === 'artist') return {
            ...base, catalog_entity: artist, items: args?.cursor ? [wrap(track)] : [wrap(album)],
            next_cursor: args?.cursor ? null : 'device-catalog:fixture:10:-',
          }
          return { ...base, catalog_entity: album, items: [wrap(track)] }
        }
        return null
      },
    })
  })

  await page.setViewportSize({ width: 940, height: 800 })
  await page.goto('/')
  await page.locator('#auth-username').fill('Listener')
  await page.locator('#auth-password').fill('synthetic fixture')
  await page.locator('#auth-password').press('Enter')
  await page.locator('#open-settings').click()
  await page.locator('#open-general-settings').click()
  const panel = page.getByRole('region', { name: 'Offline catalog' })
  await expect(panel.getByText('No snapshot connected')).toBeVisible()
  await panel.getByRole('button', { name: 'Choose snapshot' }).click()
  await expect(panel.getByText('Connected', { exact: true })).toBeVisible()
  await expect(panel.getByText(/4 GB/)).toBeVisible()
  await panel.screenshot({ path: info.outputPath('device-catalog-dark.png') })
  await panel.getByRole('button', { name: 'Choose snapshot' }).click()
  await expect(panel.getByRole('alert')).toContainText('not supported')
  await expect(panel.getByText(/offline-snapshot.sqlite/)).toBeVisible()
  await panel.getByRole('button', { name: 'Disconnect' }).click()
  await expect(panel.getByText('No snapshot connected')).toBeVisible()
  await panel.getByRole('button', { name: 'Restore previous snapshot' }).click()
  await expect(panel.getByText('Connected', { exact: true })).toBeVisible()
  await page.evaluate(() => { document.documentElement.dataset.theme = 'light' })
  await panel.screenshot({ path: info.outputPath('device-catalog-light.png') })

  await page.context().setOffline(true)
  await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false)
  await page.locator('#catalog-query').fill('Offline Artist')
  await page.locator('#catalog-query').press('Enter')
  await page.getByRole('button', { name: 'Offline Artist …AAAAAAA1 · Local catalog', exact: true }).click()
  await page.locator('#catalog-more').click()
  await expect(page.getByText('Offline Track', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Offline Release', exact: true }).click()
  await expect(page.locator('#workspace-heading')).toHaveText('Offline Release')
  await expect(page.getByText(/only saved audio/)).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Like Offline Track' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Enable track actions via server' })).toHaveCount(0)
  expect(rejected).toEqual([])

  // A previously opened Deezer profile is not a Spotify identity. With the
  // server down its exact snapshot alternatives remain selectable locally.
  const discoverFromLibrary = async () => {
    const card = page.getByRole('button', { name: 'Offline Artist', exact: true })
    await expect(card.locator('img')).toHaveAttribute('src', /^data:image/)
    await card.click()
  }
  await discoverFromLibrary()
  await expect(page.getByRole('heading', { name: 'Choose an artist' })).toBeVisible()
  await expect(page.getByRole('button', { name: /Link Offline Artist .* for offline/ })).toHaveCount(2)
  await expect(page.getByRole('button', { name: /Offline Artist Tribute/ })).toHaveCount(0)
  await page.getByRole('button', { name: 'Link Offline Artist (…AAAAAAA1) for offline', exact: true }).click()
  await expect(page).toHaveURL(/catalog\/local\/artist\/AAAAAAAAAAAAAAAAAAAAA1/)
  const placeholders = page.getByRole('status', { name: 'Loading…' })
  await expect(placeholders).toBeVisible()
  const placeholder = placeholders.locator('span').first()
  await expect(placeholder).toHaveCSS('animation-duration', '1.5s')
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await expect(placeholder).toHaveCSS('animation-name', 'none')
  showAlbums()
  await expect(page.getByRole('heading', { name: 'Downloaded albums' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Offline Release', exact: true })).toHaveCount(0)
  await expect(page.getByRole('heading', { name: 'Albums and releases' })).toHaveCount(0)
  await expect(page.locator('#catalog-more')).toHaveCount(0)
  await expect(page.getByText(/primary artist|metadata search unavailable|only saved audio/i)).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Enable track actions via server' })).toHaveCount(0)
  const cached = page.getByRole('button', { name: /Saved with cover/ })
  await expect(cached.locator('img')).toHaveAttribute('src', /^data:image/)
  await expect(page.getByRole('button', { name: /Other downloaded album/ })).toBeVisible()
  await expect(page.locator('header').filter({ has: page.locator('#workspace-heading') }).locator('img')).toHaveAttribute('src', /^data:image/)
  await expect(page.getByText('Unrelated cover', { exact: true })).toHaveCount(0)
  await page.screenshot({ path: info.outputPath('linked-offline-artist-light.png') })
  await page.evaluate(() => { document.documentElement.dataset.theme = 'dark' })
  await page.setViewportSize({ width: 700, height: 800 })
  await page.screenshot({ path: info.outputPath('linked-offline-artist-dark.png') })

  await discoverFromLibrary()
  await expect(page).toHaveURL(/catalog\/local\/artist\/AAAAAAAAAAAAAAAAAAAAA1/)
  await expect(cached).toBeVisible()
  await page.getByRole('button', { name: 'Unlink offline artist' }).click()
  await expect(page).toHaveURL(/discovery\/artist\/123/)
  await expect(page.getByRole('heading', { name: 'Choose an artist' })).toBeVisible()
})
