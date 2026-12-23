import { expect, test } from '@playwright/test'

for (const { locale, theme, width } of [
  { locale: 'en', theme: 'dark', width: 1320 },
  { locale: 'ru', theme: 'dark', width: 1866 },
  { locale: 'ru', theme: 'light', width: 320 },
]) {
  test(`removes only the selected playlist item through its menu (${locale}, ${width}px)`, async ({ page }, info) => {
    const operations: unknown[] = []
    await page.exposeFunction('recordPlaylistItemOperation', (operation: unknown) => operations.push(operation))
    await page.setViewportSize({ width, height: width === 1866 ? 900 : 920 })
    await page.addInitScript(({ locale, theme }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', theme)
      const id = '00000000-0000-4000-8000-000000000012'
      const recording = { id: '00000000-0000-4000-8000-000000000021', title: 'Duplicate fixture track', artists: [{ id: '00000000-0000-4000-8000-000000000073', name: 'Fixture Artist' }, { id: '00000000-0000-4000-8000-000000000074', name: 'Guest Artist' }], duration_ms: 195_000, version_kind: 'original' }
      const before = [
        { id: 'first-copy', recording, recording_id: recording.id, position: 0 },
        { id: 'second-copy', recording, recording_id: recording.id, position: 1 },
        { id: 'unavailable-track', recording: null, position: 2 },
        { id: 'pending-track', recording: { ...recording, id: 'pending-recording', title: 'Pending insertion' }, recording_id: 'pending-recording', position: 3, pending_insertion: true },
      ]
      let items = [...before]
      let revision = 1
      const playlist = () => ({ id, title: 'Fixture Playlist', revision, item_count: items.length })
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(command: string, args?: Record<string, unknown>) {
          if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (command === 'auth_connect') return { id: 'listener', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (command === 'playlist_page') return { items: [playlist()], next_cursor: null }
          if (command === 'playlist_items') return { playlist: playlist(), items, next_cursor: null, cached: false }
          if (command === 'playlist_remove') {
            await Reflect.get(window, 'recordPlaylistItemOperation')(args)
            items = items.filter(item => item.id !== args?.itemId)
            revision += 1
            return playlist()
          }
          if (command === 'playlist_move') throw new Error('No move action expected')
          if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (command === 'catalog_page') {
            const view = args?.view as { kind?: string }
            return { items: view?.kind === 'liked' ? [{ kind: 'recording', recording: { ...recording, like: { active: true, pending: false, conflict: false } } }] : [], next_cursor: null }
          }
          if (command === 'followed_artists' || command === 'download_queue') return []
          if (command === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          return null
        },
      })
    }, { locale, theme })

    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    if (width === 1866) {
      const expand = page.getByRole('button', { name: 'Развернуть медиатеку' })
      if (await expand.isVisible()) await expand.click()
    }
    await page.locator('#media-library [title="Fixture Playlist"]').click()
    const rows = page.locator('[data-track-row]')
    const duplicate = rows.filter({ hasText: 'Duplicate fixture track' })
    const remove = page.getByRole('menuitem', { name: locale === 'ru' ? 'Удалить из плейлиста' : 'Remove from playlist', exact: true })
    const move = locale === 'ru' ? /переместить .* (выше|ниже)/i : /^move .* (up|down)$/i
    await expect(rows).toHaveCount(4)
    await expect(rows.getByRole('button', { name: move })).toHaveCount(0)
    await expect(rows.getByRole('button', { name: /remove.*playlist|убрать.*плейлист|удалить.*плейлист/i })).toHaveCount(0)
    await expect(duplicate).toHaveCount(2)

    await rows.last().locator('button[aria-haspopup=dialog]').click()
    await expect(remove).toBeDisabled()
    await page.keyboard.press('Escape')
    await expect(remove).toHaveCount(0)

    if (width === 1866) {
      const first = duplicate.first().locator('button[aria-haspopup=dialog]')
      await first.click()
      const menu = page.locator('dialog[data-context-menu="side"]')
      await expect(menu).toHaveCSS('opacity', '1')
      await page.screenshot({ path: info.outputPath('track-menu-first-row.png') })
      await page.keyboard.press('Escape')
      await expect(menu).toHaveCount(0)
      await expect(first).toBeFocused()
    }
    const trigger = duplicate.nth(1).locator('button[aria-haspopup=dialog]')
    await trigger.click()
    await expect(remove).toBeEnabled()
    if (width === 1866) {
      const dialog = page.locator('dialog[data-context-menu="side"]')
      await expect(dialog.locator('[data-context-menu-header]')).toContainText('Duplicate fixture track')
      await expect.poll(async () => Math.round((await dialog.boundingBox())!.width)).toBe(334)
      const anchor = (await trigger.boundingBox())!
      await expect.poll(async () => Math.round((await dialog.boundingBox())!.x)).toBe(Math.round(anchor.x - 14 - 334))
      await page.keyboard.press('Escape')
      await expect(dialog).toHaveCount(0)
      await expect(trigger).toBeFocused()
      await trigger.click()
      await expect(dialog).toHaveCSS('opacity', '1')
    }
    await expect(page.getByRole('menuitem', { name: move })).toHaveCount(0)
    const artistsLabel = locale === 'ru' ? 'Перейти к исполнителям' : 'Go to artists'
    const artistToggle = page.getByRole('menuitem', { name: artistsLabel })
    await artistToggle.click()
    await expect(artistToggle).toHaveAttribute('aria-expanded', 'true')
    const artists = page.getByRole('group', { name: artistsLabel })
    await expect(artists.getByRole('menuitem')).toHaveText(['Fixture Artist', 'Guest Artist'])
    await expect(artists.getByRole('menuitem', { name: locale === 'ru' ? 'Удалить из плейлиста' : 'Remove from playlist' })).toHaveCount(0)
    const lastArtist = (await artists.getByRole('menuitem').last().boundingBox())!
    expect((await remove.boundingBox())!.y).toBeGreaterThanOrEqual(lastArtist.y + lastArtist.height)
    await page.screenshot({ path: info.outputPath(`playlist-artists-expanded-${locale}.png`), animations: 'disabled' })
    await artistToggle.click()
    await expect(artists).toHaveCount(0)
    expect(operations).toEqual([])
    await page.screenshot({ path: info.outputPath(`playlist-remove-menu-${locale}.png`), animations: 'disabled' })
    await remove.click()
    await expect(duplicate).toHaveCount(1)
    await expect(rows).toHaveCount(3)
    expect(operations).toEqual([{ playlistId: '00000000-0000-4000-8000-000000000012', itemId: 'second-copy', baseVersion: 1, operationId: expect.any(String) }])
    await page.screenshot({ path: info.outputPath(`playlist-rows-${locale}.png`) })

    await rows.nth(1).locator('button[aria-haspopup=dialog]').click()
    await expect(remove).toBeEnabled()
    await remove.click()
    await expect(rows).toHaveCount(2)
    expect(operations[1]).toEqual({ playlistId: '00000000-0000-4000-8000-000000000012', itemId: 'unavailable-track', baseVersion: 2, operationId: expect.any(String) })

    const playlistHeader = page.locator('[data-collection-header]')
    const playlistHeaderBox = (await playlistHeader.boundingBox())!
    await page.locator('#library-liked-tracks').click()
    const likedHeader = page.locator('[data-collection-header]')
    await expect(likedHeader.getByRole('heading', { name: locale === 'ru' ? 'Понравившиеся треки' : 'Liked tracks' })).toBeVisible()
    await expect(likedHeader).toContainText(locale === 'ru' ? 'Треков 1' : 'Tracks 1')
    await expect(likedHeader).toContainText(locale === 'ru' ? '0 ч 3 мин' : '0 h 3 min')
    const likedList = page.locator('[data-catalog-layout="liked"]')
    await expect(likedList.locator('[data-track-row]')).toHaveCount(1)
    const likedHeaderBox = (await likedHeader.boundingBox())!
    expect(Math.round(likedHeaderBox.width)).toBe(Math.round(playlistHeaderBox.width))
    expect((await likedList.boundingBox())!.y).toBeGreaterThan(likedHeaderBox.y + likedHeaderBox.height)
    await page.screenshot({ path: info.outputPath(`liked-header-${locale}.png`), animations: 'disabled' })
  })
}
