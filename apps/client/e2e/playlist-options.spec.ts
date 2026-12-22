import { expect, test } from '@playwright/test'

test('playlist menu opens while an online refresh is still pending', async ({ page }, info) => {
  await page.addInitScript(() => {
    const id = '00000000-0000-4000-8000-000000000042'
    const playlist = { id, title: 'Fixture Playlist', revision: 1, item_count: 1 }
    const recording = { id: '00000000-0000-4000-8000-000000000043', title: 'Local fixture track', artists: [], version_kind: 'master', duration_ms: 120000 }
    const items = [{ id: '00000000-0000-4000-8000-000000000044', playlist_id: id, recording_id: recording.id, recording, position: 0 }]
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, unknown>) {
        if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
        if (name === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
        if (name === 'playlist_page') return { items: [playlist], next_cursor: null }
        if (name === 'catalog_page') return { items: [], next_cursor: null }
        if (name === 'playlist_items') {
          if (!args?.localOnly) {
            Reflect.set(window, 'fixturePlaylistRefreshPending', true)
            return new Promise(resolve => {
              Reflect.set(window, 'fixtureFinishRefresh', () => resolve({ playlist, items, next_cursor: null, cached: false }))
            })
          }
          return { playlist, items, next_cursor: null, cached: true }
        }
        if (name === 'playlist_rename') return { ...playlist, revision: 2, title: args?.title }
        if (name === 'followed_artists' || name === 'download_queue') return []
        if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        return null
      },
    })
  })
  await page.setViewportSize({ width: 1866, height: 900 })
  await page.goto('/')
  await page.locator('#auth-username').fill('Listener')
  await page.locator('#auth-password').fill('synthetic fixture')
  await page.locator('#auth-password').press('Enter')
  const expand = page.getByRole('button', { name: 'Expand your library' })
  if (await expand.isVisible()) await expand.click()
  await page.locator('#media-library [title="Fixture Playlist"]').click()
  await expect.poll(() => page.evaluate(() => Reflect.get(window, 'fixturePlaylistRefreshPending'))).toBe(true)
  await expect(page.getByText('Local fixture track')).toBeVisible()
  const heading = page.getByRole('heading', { name: 'Fixture Playlist' })
  const header = page.locator('header').filter({ has: heading })
  const subtitle = header.locator('p').first()
  const actions = page.locator('#collection-header-actions')
  await expect(actions.locator('[data-collection-actions]')).toBeVisible()
  const titleBox = (await heading.boundingBox())!
  const subtitleBox = (await subtitle.boundingBox())!
  const actionsBox = (await actions.boundingBox())!
  expect(subtitleBox.y - (titleBox.y + titleBox.height)).toBeGreaterThanOrEqual(7)
  expect(actionsBox.y - (subtitleBox.y + subtitleBox.height)).toBeGreaterThanOrEqual(11)
  await expect(actions.locator('[data-ui-icon-button]').first()).toHaveCSS('background-color', 'rgb(27, 35, 65)')
  expect(await actions.locator('[data-ui-icon-button]').first().evaluate(el => Number.parseFloat(getComputedStyle(el).borderRadius))).toBeGreaterThanOrEqual(20)
  await page.screenshot({ path: info.outputPath('playlist-header-spacing.png') })

  const trigger = page.locator('#playlist-options')
  await trigger.click()
  const context = page.locator('dialog[data-context-menu="start"]')
  await expect(context).toBeVisible()
  await expect(context.locator('[data-context-menu-header]')).toContainText('Fixture Playlist')
  await expect.poll(async () => Math.round((await context.boundingBox())!.width)).toBe(334)
  const anchor = (await trigger.boundingBox())!
  await expect.poll(async () => Math.round((await context.boundingBox())!.x)).toBe(Math.round(anchor.x))
  await expect.poll(async () => Math.round((await context.boundingBox())!.y)).toBe(Math.round(anchor.y + anchor.height + 12))
  await page.keyboard.press('Escape')
  await expect(context).toHaveCount(0)
  await expect(trigger).toBeFocused()
  await trigger.click()
  await page.mouse.click(20, 20)
  await expect(context).toHaveCount(0)
  await expect(trigger).toBeFocused()
  await trigger.click()
  await expect(page.locator('#playlist-rename')).toBeEnabled()
  await page.screenshot({ path: info.outputPath('playlist-options-while-refreshing.png'), animations: 'disabled' })
  await page.locator('#playlist-rename').click()
  await page.locator('#playlist-rename-title').fill('Renamed while refreshing')
  await page.locator('#playlist-rename-form button[type=submit]').click()
  await expect(page.getByRole('heading', { name: 'Renamed while refreshing' })).toBeVisible()
  await page.evaluate(() => Reflect.get(window, 'fixtureFinishRefresh')())
  await expect(page.getByRole('status').filter({ hasText: /Showing the local copy/i })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Renamed while refreshing' })).toBeVisible()
})
