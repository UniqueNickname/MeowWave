import { expect, test } from '@playwright/test'

for (const { theme, width } of [{ theme: 'dark', width: 1360 }, { theme: 'light', width: 750 }]) {
  test(`artist keeps its skeleton until local and discovery results settle (${theme})`, async ({ page }, info) => {
    let resolveAlbums!: () => void
    let resolveTracks!: () => void
    const albums = new Promise<void>((resolve) => { resolveAlbums = resolve })
    const tracks = new Promise<void>((resolve) => { resolveTracks = resolve })
    await page.exposeFunction('awaitArtistAlbums', () => albums)
    await page.exposeFunction('awaitArtistTracks', () => tracks)

    await page.addInitScript((theme) => {
      localStorage.setItem('meowwave.theme', theme)
      const artist = { id: '123', name: 'Fixture Artist', release_count: 1 }
      const savedArtist = { ...artist, id: 'local-artist', discovery_id: artist.id }
      const base = { cached: false, next_cursor: null }
      const release = { id: 'release-id', title: 'Early fixture album', type: 'album', release_date: '2025', artists: [savedArtist] }
      const localAlbum = { kind: 'release', release }
      const localSingle = {
        kind: 'release',
        release: { ...release, id: 'single-id', title: 'Newer fixture single', type: 'single', release_date: '2026' },
      }
      const album = { id: '555', title: release.title, release_type: 'album', release_date: '2025', artist }
      const popular = Array.from({ length: 7 }, (_, index) => ({
        id: String(500 + index), title: `Fixture Track ${index + 1}`, artist, album, duration_ms: 185000,
      }))

      let excluded = false
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (name === 'followed_artists') return [savedArtist]
          if (name === 'playlist_page') return { items: [], next_cursor: null }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          if (name === 'download_queue') return []
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'recommendations') {
            const action = args?.action as { operation?: string; active?: boolean }
            if (action?.operation === 'artist_feedback') {
              if (action.active !== undefined) excluded = action.active
              return { active: excluded }
            }
            if (action?.operation === 'import_discovery_artist') return { id: savedArtist.id }
          }
          if (name === 'discovery_track_states') return {}
          if (name === 'catalog_page') {
            const view = args?.view as { kind: string; id?: string; filter?: string }
            if (view.kind === 'search' && view.filter === 'artist') return { ...base, items: [{ kind: 'artist', artist: savedArtist }] }
            if (view.kind === 'artist' && view.id === savedArtist.id) {
              await Reflect.get(window, 'awaitArtistAlbums')()
              Reflect.set(window, 'artistAlbumsReplyReady', true)
              return { ...base, items: [localSingle, localAlbum] }
            }
            return { ...base, items: [] }
          }
          if (name === 'catalog_discovery') {
            const request = args?.request as { scope?: string } | undefined
            if (request?.scope === 'artist') {
              await Reflect.get(window, 'awaitArtistTracks')()
              return { artists: [artist], albums: [], tracks: popular, partial: false, next_offset: null }
            }
            return { artists: [], albums: [], tracks: [], partial: false, next_offset: null }
          }
          return null
        },
      })
    }, theme)

    await page.setViewportSize({ width, height: 1240 })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    await page.getByRole('button', { name: 'Fixture Artist', exact: true }).click()

    const toolbar = page.locator('[data-collection-actions]').filter({ has: page.getByRole('button', { name: 'More actions for Fixture Artist' }) })
    await expect(toolbar.getByRole('button', { name: 'Play in order' })).toBeDisabled()
    await expect(toolbar.getByRole('button', { name: 'Shuffle play' })).toBeDisabled()
    const trackSkeleton = page.locator('[data-track-list-skeleton]')
    const albumSkeleton = page.locator('[data-media-grid-skeleton]')
    await expect(page.getByRole('tab', { name: 'Discography' })).toHaveAttribute('aria-selected', 'true')
    await expect(trackSkeleton.locator('li')).toHaveCount(5)
    await expect(albumSkeleton.getByRole('heading', { name: 'Discography', exact: true })).toBeVisible()
    await expect(albumSkeleton.locator('[aria-hidden=true]').first()).toBeVisible()
    await page.locator('#artist-popular-tab').click()
    await expect(trackSkeleton).toBeVisible()
    await page.locator('#artist-discography-tab').click()
    await expect(albumSkeleton).toBeVisible()
    await page.screenshot({ path: info.outputPath(`artist-loading-${theme}.png`) })

    resolveAlbums()
    await page.waitForFunction(() => Reflect.get(window, 'artistAlbumsReplyReady') === true)
    await page.evaluate(async () => {
      await new Promise(requestAnimationFrame)
      await new Promise(requestAnimationFrame)
    })
    const card = page.getByRole('button', { name: /^Early fixture album/ })
    await expect(card).toHaveCount(0)
    await expect(albumSkeleton).toBeVisible()
    await expect(trackSkeleton.locator('li')).toHaveCount(5)
    resolveTracks()
    await expect(trackSkeleton).toHaveCount(0)
    await expect(albumSkeleton).toHaveCount(0)
    await expect(card).toBeVisible()
    const releases = page.locator('#catalog-discovery')
    const album = releases.locator('[data-release-group="artistAlbums"]')
    const single = releases.locator('[data-release-group="artistSingles"]')
    await expect(album).toContainText('Early fixture album')
    await expect(single).toContainText('Newer fixture single')
    await releases.locator('[data-discography-filter="artistSingles"]').click()
    await expect(album).toHaveCount(0)
    await expect(single).toBeVisible()
    await releases.locator('[data-discography-filter="all"]').click()
    await page.locator('#artist-popular-tab').click()
    await expect(toolbar.getByRole('button', { name: 'Play in order' })).toBeEnabled()
    await expect(toolbar.getByRole('button', { name: 'Shuffle play' })).toBeEnabled()
    await expect(page.locator('[data-discovery-track]')).toHaveCount(5)
    await expect(page.locator('#artist-popular-toggle')).toBeEnabled()
    const actions = page.getByRole('button', { name: 'More actions for Fixture Artist' })
    await expect(page.getByRole('button', { name: 'Exclude artist from recommendations' })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Open radio', exact: true })).toHaveCount(0)
    await actions.click()
    const exclude = page.getByRole('menuitem', { name: 'Exclude artist from recommendations' })
    await expect(exclude.locator('svg.lucide-ban')).toBeVisible()
    await page.screenshot({ path: info.outputPath(`artist-ready-${theme}.png`) })
    await exclude.click()
    await expect(actions).toBeFocused()
    await actions.click()
    const restore = page.getByRole('menuitem', { name: 'Allow artist in recommendations again' })
    await expect(restore).toBeEnabled()
    await restore.click()
    await actions.click()
    await expect(exclude).toBeEnabled()
    await page.keyboard.press('Escape')
    await page.locator('#artist-popular-toggle').click()
    await expect(page.locator('[data-discovery-track]')).toHaveCount(7)
    await toolbar.getByRole('button', { name: 'Play in order' }).click()
    const player = page.locator('#local-player')
    await expect(player).toContainText('Fixture Track 1')
    await expect(toolbar.getByRole('button', { name: 'Shuffle play' })).toBeEnabled()
    // A deterministic random draw proves shuffle really chooses another row.
    await page.evaluate(() => { Math.random = () => 0.99 })
    await toolbar.getByRole('button', { name: 'Shuffle play' }).click()
    await expect(player).toContainText('Fixture Track 7')

    const libraryToggle = page.locator('#toggle-media-library')
    if (await libraryToggle.getAttribute('aria-expanded') === 'true') await libraryToggle.click()
    await expect(libraryToggle).toHaveAttribute('aria-expanded', 'false')
    const liked = page.locator('#library-liked-tracks')
    const rail = page.locator('#library-content')
    await expect(liked).toHaveAccessibleName('Liked tracks')
    const iconBox = (await liked.boundingBox())!
    const railBox = (await rail.boundingBox())!
    expect(iconBox.height).toBeLessThanOrEqual(44)
    expect(iconBox.y - railBox.y).toBeLessThanOrEqual(8)
  })
}
