import { expect, test } from '@playwright/test'

for (const fixture of [{ locale: 'ru', width: 1866, action: 'Использовать обложку для плейлиста', remove: 'Удалить из плейлиста', home: 'Главная' }, { locale: 'en', width: 1080, action: 'Use cover for playlist', remove: 'Remove from playlist', home: 'Home' }]) {
  test(`sets the playlist cover directly from a track menu (${fixture.locale})`, async ({ page }, info) => {
    await page.setViewportSize({ width: fixture.width, height: 900 })
    await page.addInitScript(({ locale }) => {
      localStorage.setItem('meowwave.locale', locale)
      const id = (index: number) => `00000000-0000-4000-8000-${String(index).padStart(12, '0')}`
      const items = Array.from({ length: 3 }, (_, index) => {
        const recording = { id: id(index + 1), title: `Cover fixture ${index + 1}`, artists: [{ id: id(444), name: 'Fixture artist' }], duration_ms: 180000, version_kind: 'original' }
        return { id: id(index + 10), recording_id: recording.id, recording, position: index }
      })
      let playlist = { id: id(50), title: 'Cover fixture playlist', revision: 1, item_count: 3, cover: id(1), cover_tracks: [id(1)] }
      let pending: string | undefined
      let finishSync: (() => void) | undefined
      Reflect.set(window, 'finishCoverSync', () => finishSync?.())
      const projected = () => pending ? { ...playlist, cover: pending, metadata_status: 'pending' } : playlist
      const edits: unknown[] = []
      Reflect.set(window, 'playlistCoverEdits', edits)
      const artwork = (key: string) => {
        if (key === id(3)) return null
        const canvas = document.createElement('canvas')
        canvas.width = canvas.height = 32
        const cx = canvas.getContext('2d')!
        cx.fillStyle = key === id(2) ? '#c16050' : '#456689'
        cx.fillRect(0, 0, 32, 32)
        return canvas.toDataURL()
      }
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (name === 'playlist_page') return { items: [projected()], next_cursor: null }
          if (name === 'playlist_items') return { playlist: projected(), items, next_cursor: null, cached: Boolean(args?.localOnly) }
          if (name === 'playlist_rename') {
            edits.push(args)
            if (args?.playlistId !== playlist.id || args?.baseVersion !== playlist.revision) throw new Error('Unexpected cover mutation')
            pending = String(args?.cover)
            return projected()
          }
          if (name === 'sync_snapshot') {
            if (pending) {
              await new Promise<void>((resolve) => { finishSync = resolve; Reflect.set(window, 'coverSyncStarted', true) })
              playlist = { ...playlist, revision: 2, cover: pending }
              pending = undefined
            }
            return null
          }
          if (name === 'catalog_artwork') return artwork(String(args?.id))
          if (name === 'catalog_metadata') return Object.fromEntries(items.map(item => [item.recording.id, item.recording]))
          if (name === 'catalog_page') return { items: [], next_cursor: null }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          if (name === 'followed_artists' || name === 'download_queue') return []
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          return null
        },
        transformCallback() { return 0 },
      })
    }, fixture)
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    const expand = page.getByRole('button', { name: fixture.locale === 'ru' ? 'Развернуть медиатеку' : 'Expand your library' })
    if (await expand.isVisible()) await expand.click()
    const playlist = page.locator('#media-library [title="Cover fixture playlist"]')
    await playlist.click()
    const rows = page.locator('main [data-track-row]')
    await expect(rows).toHaveCount(3)
    const source = rows.nth(1).locator('img')
    await expect.poll(() => source.evaluate(el => (el as HTMLImageElement).naturalWidth)).toBeGreaterThan(0)
    const artwork = await source.getAttribute('src')
    const header = page.locator('[data-collection-header] img').first()
    await expect(header).not.toHaveAttribute('src', artwork!)
    const action = page.getByRole('menuitem', { name: fixture.action })
    await rows.nth(2).locator('button[aria-haspopup=dialog]').click()
    await expect(page.getByRole('menuitem', { name: fixture.remove })).toBeVisible()
    await expect(action).toHaveCount(0)
    await page.keyboard.press('Escape')
    await rows.nth(1).locator('button[aria-haspopup=dialog]').click()
    await expect(action).toBeEnabled()
    const remove = page.getByRole('menuitem', { name: fixture.remove })
    expect((await action.boundingBox())!.y).toBeLessThan((await remove.boundingBox())!.y)
    await page.screenshot({ path: info.outputPath(`playlist-cover-action-${fixture.locale}.png`), animations: 'disabled' })
    await action.click()
    await expect(header).toHaveAttribute('src', artwork!)
    const pendingToast = page.getByText(fixture.locale === 'ru' ? 'Обложка выбрана, ожидает синхронизации' : 'Cover selected, waiting to sync', { exact: true })
    const savedToast = page.getByText(fixture.locale === 'ru' ? 'Обложка плейлиста сохранена в аккаунте' : 'Playlist cover saved to your account', { exact: true })
    await expect(pendingToast).toBeVisible()
    await expect(savedToast).toHaveCount(0)
    await expect.poll(() => page.evaluate(() => Reflect.get(window, 'coverSyncStarted'))).toBe(true)
    await page.evaluate(() => Reflect.get(window, 'finishCoverSync')())
    await expect(savedToast).toBeVisible()
    const edits = await page.evaluate(() => Reflect.get(window, 'playlistCoverEdits'))
    expect(edits).toEqual([{ playlistId: '00000000-0000-4000-8000-000000000050', baseVersion: 1, cover: '00000000-0000-4000-8000-000000000002', operationId: expect.any(String) }])
    await page.getByRole('button', { name: fixture.home, exact: true }).click()
    await playlist.click()
    await expect(header).toHaveAttribute('src', artwork!)
    await page.screenshot({ path: info.outputPath(`playlist-track-cover-saved-${fixture.locale}.png`), animations: 'disabled' })
  })
}
