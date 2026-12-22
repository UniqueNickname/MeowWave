import { expect, test } from '@playwright/test'

const root = '321305ac-7f31-4e9a-895b-50b2af271288'
const cover = `data:image/svg+xml,${encodeURIComponent(`
  <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 400" width="400" height="400">
    <rect width="400" height="400" fill="#0b8196" />
    <circle cx="200" cy="179" r="119" fill="#10212e" />
    <path d="M103 400c0-110 194-110 194 0" fill="#d5684e" />
    <ellipse cx="200" cy="188" rx="65" ry="80" fill="#f2ccb2" />
    <path d="M133 186c-12-72 32-107 67-107 59 0 86 45 65 109l-31-52-101 50" fill="#10212e" />
    <circle cx="178" cy="191" r="7" fill="#10212e" /><circle cx="223" cy="191" r="7" fill="#10212e" />
    <path d="M184 227q16 12 32 0" fill="none" stroke="#10212e" stroke-width="5" />
  </svg>`)}`

for (const scenario of [{ theme: 'dark', locale: 'en', width: 1360 }, { theme: 'light', locale: 'ru', width: 520 }]) {
  test(`confirmed artist opens one page and old external links redirect (${scenario.theme})`, async ({ page }, info) => {
    await page.setViewportSize({ width: scenario.width, height: 1000 })
    await page.addInitScript(({ theme, locale, root, cover }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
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
        id: index === 1 ? 'mc-a-51' : String(index + 50), title: `Fixture release ${title}`, artist: index === 1 ? { id: 'mc-b-42', name: 'Fixture Studio', artwork: null } : artist, release_type: title === 'W' ? 'ep' : title === 'Y' ? 'single' : 'album', release_date: `202${index}`,
      }))
      const savedX = {
        kind: 'release', release: { id: 'saved-x', discovery_id: '51', title: 'Fixture release X',
          artists: [], type: 'album', release_date: '2021' },
      }
      const savedPreferredX = { ...savedX, release: { ...savedX.release, id: 'saved-preferred-x', discovery_id: 'mc-a-51', title: '旧中文名称' } }
      const cardAliases = { '51': 'mc-a-51' }
      const coCredit = { ...recording, id: 'mc-t-222', title: 'Fixture album credit', album: albums[1] }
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
            if (request?.q === 'aikko') return { ...empty, artists: hits, albums: [albums[1]], tracks: [recording], canonical_artists: canonical, release_card_aliases: cardAliases }
            if (request?.id) return { ...empty, artists: [canonicalArtist], albums: [...albums, guestAlbum], tracks: [guestTrack, coCredit], canonical_artists: canonical, release_card_aliases: cardAliases, manual_release_merge_ids: { 51: '51' } }
            return empty
          }
          if (name === 'catalog_page') {
            const view = args?.view as { kind?: string; id?: string } | undefined
            return { items: (view?.kind === 'artist' && view.id === root) || view?.kind === 'search' ? [savedX, savedPreferredX] : [], next_cursor: null, cached: false }
          }
          if (name === 'playlist_page') return { items: [], next_cursor: null, cached: false }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          return null
        },
        transformCallback() { return 0 },
      })
    }, { ...scenario, root, cover })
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
    await expect(page.getByText('Fixture release X', { exact: true })).toHaveCount(1)
    await expect(page.getByText('旧中文名称', { exact: true })).toHaveCount(0)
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
    await expect(page.getByText(scenario.locale === 'ru' ? 'Релизов: 5' : 'Releases: 5', { exact: true })).toBeVisible()
    const releases = page.locator('#catalog-discovery')
    const albumSection = releases.getByRole('region', { name: scenario.locale === 'ru' ? 'Альбомы' : 'Albums', exact: true })
    const singleSection = releases.getByRole('region', { name: scenario.locale === 'ru' ? 'Синглы и EP' : 'Singles and EPs', exact: true })
    const guestSection = releases.getByRole('region', { name: scenario.locale === 'ru' ? 'Гостевые участия' : 'Guest appearances', exact: true })
    await expect(guestSection).toContainText('Fixture guest release')
    await expect(albumSection).not.toContainText('Fixture guest release')
    await expect(albumSection.getByText('Fixture release X', { exact: true })).toHaveCount(1)
    await expect(albumSection.getByText('旧中文名称', { exact: true })).toHaveCount(0)
    await expect(guestSection).not.toContainText('Fixture release X')
    await expect(albumSection).toContainText('Fixture release Z')
    await expect(singleSection).toContainText('Fixture release Y')
    await expect(singleSection).toContainText('Fixture release W')
    expect((await albumSection.boundingBox())!.y).toBeLessThan((await singleSection.boundingBox())!.y)
    const header = page.locator('header').filter({ has: page.locator('#workspace-heading') })
    const hero = header.locator('img')
    await expect(hero).toBeVisible()
    await expect.poll(() => header.evaluate(el => el.style.getPropertyValue('--artist-banner-rgb'))).not.toBe('')
    const frame = (await header.boundingBox())!
    const portrait = (await hero.boundingBox())!
    expect(Math.abs((portrait.x + portrait.width / 2) - (frame.x + frame.width / 2))).toBeLessThan(2)
    expect(Math.abs((portrait.y + portrait.height / 2) - (frame.y + frame.height / 2))).toBeLessThan(2)
    expect(portrait.height / frame.height).toBeGreaterThan(1)
    expect(portrait.height / frame.height).toBeLessThan(1.2)
    expect(portrait.width).toBeLessThanOrEqual(Math.min(frame.width, portrait.height) + 1)
    await header.screenshot({ path: info.outputPath('artist-banner.png') })
    await guestSection.scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('grouped-artist.png') })
    await albumSection.getByText('Fixture release X', { exact: true }).click()
    await expect(page).toHaveURL(/\/discovery\/album\/mc-a-51/)

    await page.evaluate(() => { location.hash = '/discovery/artist/mc-b-40?title=aikko' })
    await expect(page).toHaveURL(new RegExp(`/artist/${root}`))
    await expect(hero).toBeVisible()
  })
}
