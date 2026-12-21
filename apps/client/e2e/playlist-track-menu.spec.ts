import { expect, test } from '@playwright/test'

for (const { locale, theme, width } of [
  { locale: 'en', theme: 'dark', width: 1320 },
  { locale: 'ru', theme: 'light', width: 320 },
]) {
  test(`removes only the selected playlist item through its menu (${locale}, ${width}px)`, async ({ page }, info) => {
    const operations: unknown[] = []
    await page.exposeFunction('recordPlaylistItemOperation', (operation: unknown) => operations.push(operation))
    await page.setViewportSize({ width, height: 920 })
    await page.addInitScript(({ locale, theme }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', theme)
      const id = '00000000-0000-4000-8000-000000000012'
      const recording = { id: '00000000-0000-4000-8000-000000000021', title: 'Duplicate fixture track', artists: [], duration_ms: 195_000, version_kind: 'original' }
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
          if (command === 'catalog_page') return { items: [], next_cursor: null }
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
    await page.getByRole('button', { name: 'Fixture Playlist', exact: true }).click()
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

    await duplicate.nth(1).locator('button[aria-haspopup=dialog]').click()
    await expect(remove).toBeEnabled()
    await expect(page.getByRole('menuitem', { name: move })).toHaveCount(0)
    await page.screenshot({ path: info.outputPath(`playlist-remove-menu-${locale}.png`) })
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
  })
}
