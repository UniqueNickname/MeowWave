import { expect, test } from '@playwright/test'

const root = '321305ac-7f31-4e9a-895b-50b2af271288'

for (const scenario of [{ theme: 'dark', locale: 'en', width: 1360 }, { theme: 'light', locale: 'ru', width: 520 }]) {
  test(`confirmed artist opens one page and old external links redirect (${scenario.theme})`, async ({ page }, info) => {
    await page.setViewportSize({ width: scenario.width, height: 1000 })
    await page.addInitScript(({ theme, locale, root }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      const cover = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jqlsAAAAASUVORK5CYII='
      const artist = { id: '18', name: 'Aikko', artwork: null }
      const hits = [artist, { id: 'mc-b-40', name: 'aikko', artwork: null }, { id: 'mc-b-41', name: 'Aiko', artwork: null }]
      const canonical = { 18: root, 'mc-b-40': root }
      const featured = { id: '29', name: 'Fixture Guest', artwork: null }
      const recording = {
        id: '200', title: 'Fixture collaboration', artist: hits[1], contributors: [hits[0], featured],
        duration_ms: 143000, album: null, explicit: null,
      }
      const canonicalArtist = { id: root, name: 'Aikko', artwork: null }
      const guestAlbum = { id: '88', title: 'Fixture guest release', artist: featured, release_type: 'album', release_date: '2025' }
      const guestTrack = { ...recording, album: guestAlbum }
      const albums = ['W', 'X', 'Y', 'Z'].map((title, index) => ({
        id: String(index + 50), title: `Fixture release ${title}`, artist, release_type: title === 'W' ? 'ep' : title === 'Y' ? 'single' : 'album', release_date: `202${index}`,
      }))
      const savedX = {
        kind: 'release', release: { id: 'saved-x', discovery_id: 'mc-a-51', title: 'Fixture release X',
          artists: [], type: 'album', release_date: '2021' },
      }
      const cardAliases = { 'mc-a-51': '51' }
      const empty = { artists: [], albums: [], tracks: [], partial: false, next_offset: null }
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return { status: 'active', username: 'Listener', id: 'demo', role: 'user', version: 1 }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'first', items: [] }
          if (name === 'catalog_artist_profile') return canonicalArtist
          if (name === 'catalog_artwork' && args?.kind === 'artist' && args.id === root) return cover
          if (name === 'artist_release_visibility') return { hidden_releases: [], release_visibility_ids: {} }
          if (name === 'catalog_discovery') {
            const request = args?.request as { q?: string; id?: string } | undefined
            if (request?.q === 'aikko') return { ...empty, artists: hits, tracks: [recording], canonical_artists: canonical }
            if (request?.id) return { ...empty, artists: [canonicalArtist], albums: [...albums, guestAlbum], tracks: [guestTrack], canonical_artists: canonical, release_card_aliases: cardAliases }
            return empty
          }
          if (name === 'catalog_page') {
            const view = args?.view as { kind?: string; id?: string } | undefined
            return { items: view?.kind === 'artist' && view.id === root ? [savedX] : [], next_cursor: null, cached: false }
          }
          if (name === 'playlist_page') return { items: [], next_cursor: null, cached: false }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          return null
        },
        transformCallback() { return 0 },
      })
    }, { ...scenario, root })
    await page.goto('/#/search?q=aikko')
    const login = page.locator('#auth-username')
    if (await login.isVisible()) {
      await login.fill('Listener')
      await page.locator('#auth-password').fill('synthetic fixture')
      await page.locator('#auth-password').press('Enter')
    }
    const card = page.getByText('Aikko', { exact: true })
    await expect(card).toHaveCount(1)
    await expect(page.getByText('Aiko', { exact: true })).toBeVisible()
    await expect(page.getByText('Deezer · Monochrome', { exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath('search-artist.png') })
    const actions = page.getByRole('button', { name: scenario.locale === 'ru'
      ? 'Действия для «Fixture collaboration»' : 'More actions for Fixture collaboration' })
    await actions.click()
    await page.getByRole('menuitem', { name: scenario.locale === 'ru' ? 'Перейти к исполнителям' : 'Go to artists' }).click()
    await expect(page.getByRole('menuitem', { name: 'Fixture Guest', exact: true })).toBeVisible()
    const unified = page.getByRole('menuitem', { name: /^aikko$/i })
    await expect(unified).toHaveCount(1)
    await unified.click()
    await expect(page).toHaveURL(new RegExp(`/artist/${root}`))
    await expect(page.getByText('Fixture release Z', { exact: true })).toBeVisible()
    await expect(page.getByText('Fixture release X', { exact: true })).toHaveCount(1)
    await expect(page.getByText(scenario.locale === 'ru' ? 'Релизов: 5' : 'Releases: 5', { exact: true })).toBeVisible()
    const releases = page.locator('#catalog-discovery')
    const albumSection = releases.getByRole('region', { name: scenario.locale === 'ru' ? 'Альбомы' : 'Albums', exact: true })
    const singleSection = releases.getByRole('region', { name: scenario.locale === 'ru' ? 'Синглы и EP' : 'Singles and EPs', exact: true })
    const guestSection = releases.getByRole('region', { name: scenario.locale === 'ru' ? 'Гостевые участия' : 'Guest appearances', exact: true })
    await expect(guestSection).toContainText('Fixture guest release')
    await expect(albumSection).not.toContainText('Fixture guest release')
    await expect(albumSection).toContainText('Fixture release Z')
    await expect(singleSection).toContainText('Fixture release Y')
    await expect(singleSection).toContainText('Fixture release W')
    expect((await albumSection.boundingBox())!.y).toBeLessThan((await singleSection.boundingBox())!.y)
    const hero = page.locator('header').filter({ has: page.locator('#workspace-heading') }).locator('img')
    await expect(hero).toBeVisible()
    await guestSection.scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('grouped-artist.png') })
    await page.getByText('Fixture release X', { exact: true }).click()
    await expect(page).toHaveURL(/\/discovery\/album\/mc-a-51/)

    await page.evaluate(() => { location.hash = '/discovery/artist/mc-b-40?title=aikko' })
    await expect(page).toHaveURL(new RegExp(`/artist/${root}`))
    await expect(hero).toBeVisible()
  })
}
