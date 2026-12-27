import { expect, test } from '@playwright/test'

for (const { width, locale } of [{ width: 1866, locale: 'ru' }, { width: 1024, locale: 'en' }, { width: 530, locale: 'en' }]) {
  test(`fullscreen player returns to the same position and route (${locale}, ${width}px)`, async ({ page }, info) => {
    test.setTimeout(45_000)
    await page.setViewportSize({ width, height: 900 })
    await page.addInitScript(({ locale }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', 'dark')
      const id = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`
      const artist = { id: id(2), name: 'Fixture Artist' }
      const album = { id: id(3), title: 'Fixture Album', type: 'album', artists: [artist] }
      const track = { id: id(1), title: 'Fixture track', artists: [artist], duration_ms: 180000, version_kind: 'original', metadata: { album_title: album.title, release_id: album.id } }
      const playlist = { id: id(4), title: 'Fixture Playlist', revision: 1, item_count: 1 }
      let current = false
      let generation = 1
      const calls: string[] = []
      Reflect.set(window, 'fullscreenAudioCalls', calls)
      const audio = () => ({ generation, title: current ? track.title : null, track_id: current ? track.id : undefined,
        state: current ? 'playing' : 'idle', position_ms: current ? 25000 : 0, duration_ms: current ? track.duration_ms : null, can_seek: current, volume: 0.5 })
      const canvas = document.createElement('canvas')
      canvas.width = canvas.height = 96
      const ctx = canvas.getContext('2d')!
      ctx.fillStyle = '#275a7d'
      ctx.fillRect(0, 0, 96, 96)
      const artwork = canvas.toDataURL()
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect') return { id: id(5), username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (name === 'playlist_page') return { items: [playlist], next_cursor: null }
          if (name === 'playlist_items') return { playlist, items: [{ id: id(6), recording_id: track.id, recording: track, position: 0, added_at: 1700000000000 }], next_cursor: null, cached: false }
          if (name === 'catalog_page') {
            const view = args?.view as { kind?: string }
            return { items: view?.kind === 'release' ? [{ kind: 'recording', recording: track }] : [], next_cursor: null }
          }
          if (name === 'catalog_artwork') return artwork
          if (name === 'catalog_metadata') return { [track.id]: track }
          if (name === 'player_recording') return track
          if (name === 'audio_open_catalog_source') {
            calls.push(name)
            current = true
            generation = Number(args?.generation ?? generation + 1)
            return audio()
          }
          if (name === 'audio_control') {
            if ((args?.action as { kind?: string })?.kind === 'stop') calls.push('stop')
            return audio()
          }
          if (name === 'audio_prefetch_catalog_source') return true
          if (name === 'lyrics_resolve') return { error: null, cached: true, text: { format: 'lrc', offset_ms: 0, lines: [{ timestamp_ms: 0, text: 'Fixture lyric line' }] } }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          return null
        },
        transformCallback() { return 0 },
      })
    }, { locale })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    await page.locator('#media-library [title="Fixture Playlist"]').click()
    const row = page.locator('main [data-track-row]').first()
    await row.getByRole('button', { name: /Fixture track/ }).first().click()
    const open = page.locator('#toggle-fullscreen-player')
    const full = page.locator('#fullscreen-player[open]')
    const close = full.locator('#close-fullscreen-player')
    const path = () => page.evaluate(() => location.hash)
    const original = await path()
    await open.scrollIntoViewIfNeeded()
    await expect(open).toBeVisible()
    await page.evaluate(() => document.fonts.ready)
    const initialAudioCalls = await page.evaluate(() => Reflect.get(window, 'fullscreenAudioCalls'))
    const before = (await open.boundingBox())!
    await page.screenshot({ path: info.outputPath('normal.png'), animations: 'disabled' })
    await open.click()
    await expect(full).toBeVisible()
    await page.screenshot({ path: info.outputPath('expanded.png'), animations: 'disabled' })
    const after = (await close.boundingBox())!
    for (const axis of ['x', 'y', 'width', 'height'] as const) expect(Math.abs(after[axis] - before[axis])).toBeLessThan(0.5)
    await page.mouse.click(before.x + before.width / 2, before.y + before.height / 2)
    await expect(full).toHaveCount(0)
    expect(await path()).toBe(original)

    await page.locator('#player-artwork').click()
    await expect(full).toBeVisible()
    await full.getByRole('button', { name: locale === 'ru' ? 'Назад' : 'Back', exact: true }).click()
    await expect(full).toHaveCount(0)
    expect(await path()).toBe(original)

    await open.click()
    await expect(full).toBeVisible()
    await page.keyboard.press('Alt+ArrowLeft')
    await expect(full).toHaveCount(0)
    expect(await path()).toBe(original)

    await open.click()
    await expect(full).toBeVisible()
    await page.goBack()
    await expect(full).toHaveCount(0)
    await expect.poll(path).toBe(original)
    await page.locator('header').getByRole('button', { name: locale === 'ru' ? 'Назад' : 'Back', exact: true }).click()
    await expect.poll(path).toBe('#/')

    await open.click()
    await expect(full).toBeVisible()
    await full.locator('button[aria-haspopup="dialog"]').click()
    await page.getByRole('menuitem', { name: locale === 'ru' ? 'Перейти к альбому' : 'Go to album', exact: true }).click()
    await expect(full).toHaveCount(0)
    await expect.poll(path).toContain('/album/00000000-0000-4000-8000-000000000003')
    await open.click()
    await expect(full).toBeVisible()
    await full.getByRole('button', { name: 'Fixture Artist', exact: true }).click()
    await expect(full).toHaveCount(0)
    await expect.poll(path).toContain('/artist/00000000-0000-4000-8000-000000000002')
    await open.click()
    await expect(full).toBeVisible()
    await full.getByRole('button', { name: 'Fixture Artist', exact: true }).click()
    await expect(full).toHaveCount(0)
    await expect.poll(path).toContain('/artist/00000000-0000-4000-8000-000000000002')
    await page.goBack()
    await expect.poll(path).toContain('/album/00000000-0000-4000-8000-000000000003')
    expect(await page.evaluate(() => Reflect.get(window, 'fullscreenAudioCalls'))).toEqual(initialAudioCalls)
  })
}
