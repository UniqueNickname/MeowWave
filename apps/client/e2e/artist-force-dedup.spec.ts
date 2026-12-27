import { expect, test } from '@playwright/test'

const artistId = '321305ac-7f31-4e9a-895b-50b2af271288'

for (const role of ['admin', 'user'] as const) {
  test(`forced artist analysis is scoped to the current desktop ${role}`, async ({ page }) => {
    test.setTimeout(35_000)
    await page.setViewportSize({ width: 1120, height: 900 })
    const calls: string[] = []
    await page.exposeFunction('forceArtistFixture', (id: string) => { calls.push(id) })
    await page.addInitScript(({ artistId, role }) => {
      localStorage.setItem('meowwave.theme', 'dark')
      localStorage.setItem('meowwave.locale', 'ru')
      const account = { status: 'active', username: 'Listener', id: 'fixture', role, version: 1 }
      const artist = { id: artistId, name: 'Fixture Artist', artwork: null }
      const a = { id: '3214', title: 'Fixture album', artwork: null, artist, release_type: 'album', release_date: '2025-01-01' }
      const b = { ...a, id: 'mc-a-42', title: 'Duplicate album' }
      let complete = false
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return account
          if (name === 'catalog_artist_profile') return artist
          if (name === 'catalog_page') return { items: [], next_cursor: null, cached: false }
          if (name === 'catalog_discovery') return {
            artists: [artist], albums: complete ? [a] : [a, b], tracks: [], partial: false, next_offset: null,
            release_card_aliases: complete ? { [b.id]: a.id } : {},
          }
          if (name === 'artist_release_visibility') return { release_visibility_ids: { [a.id]: a.id, [b.id]: complete ? a.id : b.id }, hidden_releases: [] }
          if (name === 'import_metadata_lookup') return { providers: [], ai_enabled: false }
          if (name === 'catalog_artist_deduplicate') {
            await Reflect.get(window, 'forceArtistFixture')(args?.artistId)
            complete = true
            return { artist_id: artistId, partial: false, artist_profiles: 2, releases: 1, release_aliases: 1 }
          }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'first', items: [] }
          if (name === 'playlist_page') return { items: [], next_cursor: null, cached: false }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          return null
        },
        transformCallback() { return 0 },
      })
    }, { artistId, role })
    await page.goto(`/#/artist/${artistId}`)
    const login = page.locator('#auth-username')
    if (await login.isVisible()) {
      await login.fill('Listener')
      await page.locator('#auth-password').fill('synthetic fixture')
      await page.locator('#auth-password').press('Enter')
    }
    await expect(page.getByText('Duplicate album', { exact: true })).toBeVisible()
    const trigger = page.getByRole('button', { name: `Действия для «${artistId}»` })
    await trigger.click()
    const action = page.getByRole('menuitem', { name: 'Найти и объединить дубли' })
    if (role === 'user') {
      await expect(action).toHaveCount(0)
      expect(calls).toEqual([])
      return
    }
    await expect(action).toBeVisible()
    await page.screenshot({ path: '/tmp/artist-force-dedup-menu.png' })
    await action.click()
    await expect(page.getByText(/ИИ выключен|AI is off/).first()).toBeVisible()
    await page.screenshot({ path: '/tmp/artist-ai-disabled.png' })
    await expect.poll(() => calls).toEqual([artistId])
    await expect(page.getByText('Duplicate album', { exact: true })).toHaveCount(0)
    // A second explicit click must still run even seconds after completion.
    await trigger.click()
    await action.click()
    await expect.poll(() => calls).toEqual([artistId, artistId])
  })
}
