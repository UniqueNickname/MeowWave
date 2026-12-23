import { expect, test } from '@playwright/test'

for (const locale of ['en', 'ru']) {
  test(`artist discography shows all releases at both panel widths and filters loaded releases (${locale})`, async ({ page }, info) => {
    test.setTimeout(35_000)
    await page.setViewportSize({ width: 1866, height: 900 })
    await page.addInitScript(locale => {
      localStorage.setItem('meowwave.locale', locale)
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
          if (name === 'catalog_page') return { items: [], next_cursor: null, cached: false }
          if (name === 'playlist_page') return { items: [
            { id: 'fixture-playlist', title: 'Anime On Replay', revision: 1, item_count: 76 },
            { id: 'fixture-playlist-2', title: 'Nyan', revision: 1, item_count: 13 },
          ], next_cursor: null, cached: false }
          if (name === 'followed_artists') return [artist]
          if (name === 'catalog_discovery') {
            const request = args?.request as { scope?: string; offset?: number }
            const offset = request.offset ?? 0
            offsets.push(offset)
            const tracks = sessionStorage.getItem('fixture.popular') && offset === 0
              ? Array.from({ length: 10 }, (_, index) => ({
                id: String(3000 + index), title: `Popular Track ${index + 1}`, artist, album: albums[index], duration_ms: 183000, explicit: false,
              })) : []
            return { artists: [artist], albums: albums.slice(offset, offset + 80), tracks, partial: false, next_offset: offset === 0 ? 80 : null }
          }
          if (name === 'artist_release_visibility') return { release_visibility_ids: Object.fromEntries(albums.map(album => [album.id, album.id])), hidden_releases: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'none', items: [] }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_queue' || name === 'saved_albums') return []
          if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          return null
        },
        transformCallback() { return 0 },
      })
    }, locale)
    await page.goto('/#/artist/11111111-1111-4111-8111-111111111111?title=Fixture%20Artist')
    const expandLibrary = page.getByRole('button', { name: locale === 'ru' ? 'Развернуть медиатеку' : 'Expand your library' })
    if (await expandLibrary.isVisible()) await expandLibrary.click()
    const library = page.locator('#media-library')
    const shellBounds = async () => {
      const bounds = async (selector: string) => {
        const box = (await page.locator(selector).boundingBox())!
        return Object.fromEntries(Object.entries(box).map(([key, value]) => [key, Math.round(value)]))
      }
      return {
        library: await bounds('#media-library'),
        main: await bounds('[data-library-layout] > main'),
        player: await bounds('[data-player-bar]'),
      }
    }
    await expect.poll(shellBounds).toEqual({
      library: { x: 20, y: 100, width: 264, height: 668 },
      main: { x: 304, y: 100, width: 1542, height: 668 },
      player: { x: 20, y: 788, width: 1826, height: 96 },
    })
    const filters = library.getByRole('group').getByRole('button')
    await expect(filters).toHaveCount(4)
    const filterBoxes = await filters.evaluateAll(elements => elements.map(el => el.getBoundingClientRect().toJSON()))
    expect(filterBoxes[0]!.y).toBe(filterBoxes[1]!.y)
    expect(filterBoxes[2]!.y).toBe(filterBoxes[3]!.y)
    expect(filterBoxes[2]!.y).toBeGreaterThan(filterBoxes[0]!.y)
    expect(Math.abs(filterBoxes[0]!.width - filterBoxes[1]!.width)).toBeLessThan(0.1)
    await expect(library.locator('#library-search')).toHaveCount(0)
    await expect(library.locator('[title="Anime On Replay"]')).toContainText(locale === 'ru' ? 'Плейлист · 76 треков' : 'Playlist · 76 tracks')
    await expect(library.locator('[title="Fixture Artist"]')).toHaveAttribute('aria-current', 'true')
    await library.screenshot({ path: info.outputPath('library-rail.png') })
    await library.locator('#toggle-library-search').click()
    await expect(library.locator('#library-search')).toBeFocused()
    await library.locator('#library-search').fill('Nyan')
    await expect(library.locator('[title="Anime On Replay"]')).toHaveCount(0)
    await library.locator('#library-search').press('Escape')
    await expect(library.locator('#toggle-library-search')).toBeFocused()
    await expect(library.locator('[title="Anime On Replay"]')).toBeVisible()
    const grid = page.locator('[data-discography-grid]')
    const cards = grid.locator('[data-release-group]')
    await expect(page.locator('#artist-discography-tab')).toHaveAttribute('aria-selected', 'true')
    await expect(cards).toHaveCount(126)
    await expect(cards.first()).toContainText('Release 001')
    await expect(page.locator('html')).toHaveAttribute('data-ambient-desktop', '')
    const titleStyle = await cards.first().locator('strong').evaluate(el => {
      const style = getComputedStyle(el)
      return { size: style.fontSize, lineHeight: style.lineHeight, weight: style.fontWeight }
    })
    expect(titleStyle).toEqual({ size: '15px', lineHeight: '22px', weight: '700' })
    async function verifyToolbar() {
      const tabs = page.locator('#artist-discography-tab, #artist-popular-tab')
      const bar = page.locator('[data-discography-header]')
      const frames = await tabs.evaluateAll(elements => elements.map(el => ({ top: el.getBoundingClientRect().top, bottom: el.getBoundingClientRect().bottom, width: el.clientWidth, scroll: el.scrollWidth })))
      expect(frames[0]!.top).toBe(frames[1]!.top)
      expect(frames.every(f => f.width >= f.scroll - 1)).toBe(true)
      const header = (await bar.boundingBox())!
      const card = (await cards.first().boundingBox())!
      expect(header.y + header.height).toBeLessThanOrEqual(card.y + 1)
      expect(await page.locator('#discography-sort span').evaluate(el => el.clientWidth >= el.scrollWidth - 1)).toBe(true)
    }
    await verifyToolbar()
    const artBounds = async (index: number) => {
      const box = (await cards.nth(index).locator('button > span').first().boundingBox())!
      return Object.fromEntries(Object.entries(box).map(([key, value]) => [key, Math.round(value)]))
    }
    await expect.poll(() => artBounds(0)).toEqual({ x: 328, y: 306, width: 150, height: 150 })
    await expect.poll(() => artBounds(1)).toEqual({ x: 496, y: 306, width: 150, height: 150 })
    await expect.poll(() => artBounds(9)).toEqual({ x: 328, y: 530, width: 150, height: 150 })
    await expect(page.locator('#discography-sort')).toHaveCSS('min-height', '42px')
    await page.screenshot({ path: info.outputPath('discography-wide.png') })
    await expect(cards.last()).toContainText('Release 126')
    await expect(page.locator('[data-discography-page]')).toHaveCount(0)
    await page.locator('#toggle-playback-panel').click()
    await expect(page.locator('#playback-panel')).toBeVisible()
    await expect.poll(shellBounds).toEqual({
      library: { x: 20, y: 100, width: 264, height: 668 },
      main: { x: 304, y: 100, width: 1088, height: 668 },
      player: { x: 20, y: 788, width: 1826, height: 96 },
    })
    await expect.poll(async () => {
      const box = (await page.locator('#playback-panel').boundingBox())!
      return { x: Math.round(box.x), y: Math.round(box.y), width: Math.round(box.width), height: Math.round(box.height) }
    }).toEqual({ x: 1412, y: 100, width: 434, height: 668 })
    await expect(cards).toHaveCount(126)
    await verifyToolbar()
    await page.screenshot({ path: info.outputPath('discography-queue.png') })
    await expect(page.locator('#discography-more')).toHaveCount(0)
    await expect(cards).toHaveCount(126)
    await expect(cards.last()).toContainText('Release 126')
    await expect(page.locator('[data-discography-page]')).toHaveCount(0)
    await page.locator('[data-discography-filter="artistSingles"]').click()
    await expect(cards.first()).toContainText('Release 002')
    await expect(grid.locator('[data-release-group="artistAlbums"]')).toHaveCount(0)
    const searchToggle = page.locator('#discography-search-toggle')
    // Wait for the responsive grid transition itself, not just the button's visibility.
    // Deliberately slow it to cover the Windows CI race: the old test sampled an
    // intermediate toolbar wrap (28px taller) while the viewport was still changing.
    const workspace = page.locator('[data-library-layout]')
    await workspace.evaluate(el => { (el as HTMLElement).style.transitionDuration = '900ms' })
    async function settleWorkspace() {
      await workspace.evaluate(async (el) => {
        await document.fonts.ready
        // Give styles/layout one frame before inspecting CSS transitions.
        await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())))
        await Promise.all(el.getAnimations().map(animation => animation.finished.catch(() => undefined)))
      })
      await searchToggle.scrollIntoViewIfNeeded()
    }
    async function layout() {
      return {
        y: (await cards.first().boundingBox())!.y,
        height: (await page.locator('[data-discography-header]').boundingBox())!.height,
        scrollTop: await page.locator('main').evaluate(el => el.scrollTop),
      }
    }
    // Opening and cancelling search must not shift the grid even when the toolbar wraps.
    for (const width of [1866, 1360, 1100]) {
      await page.setViewportSize({ width, height: 900 })
      await expect(searchToggle).toBeVisible()
      await settleWorkspace()
      const before = await layout()
      await searchToggle.click()
      await expect(page.locator('#discography-search')).toBeFocused()
      await expect.poll(layout).toEqual(before)
      await page.locator('#discography-search').press('Escape')
      await expect.poll(layout).toEqual(before)
    }
    await page.setViewportSize({ width: 1866, height: 900 })
    await settleWorkspace()
    await workspace.evaluate(el => { (el as HTMLElement).style.removeProperty('transition-duration') })
    await searchToggle.click()
    await expect(page.locator('#artist-popular-tab')).not.toBeVisible()
    await expect(page.locator('#discography-sort')).not.toBeVisible()
    await expect(page.locator('[data-discography-filter="all"]')).not.toBeVisible()
    await expect(page.locator('#discography-search')).toBeFocused()
    await page.locator('#discography-search').fill('126')
    await page.screenshot({ path: info.outputPath('discography-search-expanded.png') })
    if (locale === 'ru') await page.locator('[data-discography-header] form button[type=submit]').click()
    else await page.locator('#discography-search').press('Enter')
    await expect(searchToggle).toBeFocused()
    await expect(page.locator('#artist-popular-tab')).toBeVisible()
    await expect(page.locator('#discography-sort')).toBeVisible()
    await expect(searchToggle).toHaveAttribute('aria-pressed', 'true')
    await expect(cards).toHaveCount(1)
    await expect(cards.first()).toContainText('Release 126')
    await searchToggle.click()
    await expect(page.locator('#discography-search')).toHaveValue('126')
    await page.locator('#discography-search').fill('unsubmitted')
    await page.locator('#discography-search').press('Escape')
    await expect(cards).toHaveCount(1)
    await searchToggle.click()
    await expect(page.locator('#discography-search')).toHaveValue('126')
    await page.locator('#discography-search').fill('')
    await page.locator('#discography-search').press('Enter')
    await expect(searchToggle).toHaveAttribute('aria-pressed', 'false')
    await page.locator('#discography-sort').click()
    await page.getByRole('option', { name: locale === 'ru' ? 'Сначала старые' : 'Oldest first' }).click()
    await expect(cards.first()).toContainText('Release 126')
    await page.locator('#artist-popular-tab').click()
    await expect(page.getByText(locale === 'ru' ? 'Нет доступных популярных треков.' : 'No popular tracks available.')).toBeVisible()
    await page.locator('#artist-discography-tab').click()
    await expect(cards.first()).toContainText('Release 126')
    expect(await page.evaluate(() => Reflect.get(window, 'fixtureOffsets'))).toEqual([0, 80])
    // Reopen with ten actual provider-returned popular recordings, retaining the earlier empty-state check.
    await page.evaluate(() => sessionStorage.setItem('fixture.popular', '1'))
    await page.reload()
    await expect(cards).toHaveCount(126)
    await page.locator('#artist-popular-tab').click()
    const rows = page.locator('#artist-popular-panel [data-track-row]')
    await expect(rows).toHaveCount(8)
    await expect(rows.first()).toContainText('Popular Track 1')
    await expect(page.locator('#artist-popular-tab')).toHaveAttribute('aria-selected', 'true')
    const queue = page.locator('#playback-panel')
    if (await queue.isVisible()) await page.locator('#toggle-playback-panel').click()
    await expect.poll(async () => Math.round((await page.locator('[data-library-layout] > main').boundingBox())!.width)).toBe(1542)
    await page.mouse.move(1, 1)
    await expect.poll(async () => Math.round((await rows.first().boundingBox())!.y)).toBe(296)
    await expect.poll(async () => Math.round((await rows.first().locator('[data-track-row-album]').boundingBox())!.x)).toBe(978)
    await page.screenshot({ path: info.outputPath('artist-popular-wide.png') })
    await page.locator('#toggle-playback-panel').click()
    await expect.poll(async () => Math.round((await page.locator('[data-library-layout] > main').boundingBox())!.width)).toBe(1088)
    await expect(page.locator('#artist-popular-tab')).toHaveAttribute('aria-selected', 'true')
    await expect(rows).toHaveCount(8)
    await page.screenshot({ path: info.outputPath('artist-popular-queue.png') })
  })
}
