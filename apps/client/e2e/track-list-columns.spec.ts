import type { Locator } from '@playwright/test'
import { expect, test } from '@playwright/test'

async function expectOrder(...elements: Locator[]) {
  const boxes = await Promise.all(elements.map(element => element.boundingBox()))
  for (const box of boxes) expect(box).not.toBeNull()
  for (let i = 1; i < boxes.length; i += 1) {
    expect(boxes[i - 1]!.x + boxes[i - 1]!.width).toBeLessThanOrEqual(boxes[i]!.x + 1)
  }
}

const listId = '00000000-0000-4000-8000-000000000012'
const albumId = '00000000-0000-4000-8000-000000000013'
const title = 'Fixture Track with a very long title — Длинное название в узком окне'

for (const { theme, locale, width } of [
  { theme: 'dark', locale: 'en', width: 1360 },
  { theme: 'light', locale: 'ru', width: 320 },
]) {
  test(`aligns actions and omits the album column only inside releases (${theme}, ${locale}, ${width}px)`, async ({ page }, info) => {
    await page.setViewportSize({ width, height: 850 })
    await page.addInitScript(({ theme, locale, title, listId, albumId }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      const artist = { id: 'artist', name: 'Fixture Artist' }
      const album = { id: albumId, title: 'Fixture Release', type: 'album', release_date: '2024', artists: [artist] }
      const tracks = [title, 'Pending fixture track', 'Available fixture track'].map((name, index) => ({
        id: `00000000-0000-4000-8000-00000000010${index}`,
        title: name, artists: [artist], duration_ms: 182_000, version_kind: 'original', position: index + 1,
        metadata: { album_title: album.title },
        like: { active: index === 0, pending: false, conflict: false },
      }))
      const playlist = { id: listId, title: 'Fixture Playlist', revision: 1, item_count: tracks.length }
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(command: string, args?: Record<string, unknown>) {
          if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (command === 'auth_connect') return { id: 'listener', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (command === 'playlist_page') return { items: [playlist], next_cursor: null }
          if (command === 'playlist_items') return {
            playlist, cached: false, next_cursor: null,
            items: tracks.map((recording, position) => ({ id: recording.id, recording, position, added_at: 1730422800000 })),
          }
          if (command === 'catalog_page') {
            const view = args?.view as { kind?: string }
            return {
              items: view?.kind === 'release' || view?.kind === 'liked'
                ? tracks.map(recording => ({ kind: 'recording', recording }))
                : [],
              cached: false, next_cursor: null,
            }
          }
          if (command === 'download_inventory_snapshot') return {
            revision: 'fixture', items: [{ recording_id: tracks[0]!.id, title, duration_ms: 182_000, size_bytes: 100 }],
          }
          if (command === 'download_queue') return [{ operation_id: 'pending', recording_id: tracks[1]!.id, title: tracks[1]!.title, phase: 'queued', error: null }]
          if (command === 'followed_artists') return []
          if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
          return null
        },
      })
    }, { theme, locale, title, listId, albumId })

    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    await expect(page.locator('#catalog-query')).toBeVisible()
    await page.evaluate((hash) => { location.hash = hash }, `#/album/${albumId}?title=Fixture%20Release`)
    const rows = page.locator('[data-track-row]')
    const list = page.locator('[data-track-list]').filter({ has: page.getByText(title, { exact: true }) })
    await expect(rows).toHaveCount(3)
    await expect(list.locator('[data-track-list-album], [data-track-row-album]')).toHaveCount(0)
    const first = rows.first()
    const like = first.getByRole('button', { name: locale === 'ru' ? `Лайк: ${title}` : `Like ${title}`, exact: true })
    const download = first.getByRole('button', { name: locale === 'ru' ? `«${title}» скачана` : `${title} downloaded`, exact: true })
    const menu = first.getByRole('button', { name: locale === 'ru' ? `Действия для «${title}»` : `More actions for ${title}`, exact: true })
    const duration = first.locator('[data-track-row-duration]')
    await expect(like).toHaveAttribute('aria-pressed', 'true')
    await expect(duration).toHaveText('3:02')
    await expectOrder(like, download, duration, menu)
    const pendingLabel = locale === 'ru' ? 'Скачивание «Pending fixture track»' : 'Downloading Pending fixture track'
    await expect(rows.nth(1).getByRole('button', { name: pendingLabel })).toHaveAttribute('aria-busy', 'true')
    await expect(rows.nth(1).getByRole('button', { name: pendingLabel })).toBeDisabled()
    await expect(rows.nth(2).getByRole('button', { name: locale === 'ru' ? 'Скачать «Available fixture track»' : 'Download Available fixture track' })).toBeEnabled()

    await like.focus()
    await page.keyboard.press('Tab')
    await expect(download).toBeFocused()
    await page.keyboard.press('Tab')
    await expect(menu).toBeFocused()
    if (width > 640) await menu.press('Enter')
    else await menu.click()
    await expect(page.getByRole('dialog').filter({ hasText: title })).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(page.getByRole('dialog').filter({ hasText: title })).toHaveCount(0)
    await page.screenshot({ path: info.outputPath(`album-${theme}-${locale}.png`) })

    if (width > 640) {
      const heading = await list.locator('[data-track-list-duration]').boundingBox()
      const cell = await duration.boundingBox()
      expect(heading).not.toBeNull()
      expect(cell).not.toBeNull()
      expect(Math.abs(heading!.x - cell!.x)).toBeLessThanOrEqual(1)
    }

    await page.evaluate((hash) => { location.hash = hash }, `#/playlist/${listId}`)
    await expect(page.getByRole('heading', { name: 'Fixture Playlist' })).toBeVisible()
    await expect(rows).toHaveCount(3)
    await expect(list.locator('[data-track-list-album]')).toHaveText(locale === 'ru' ? 'Альбом' : 'Album')
    await expect(first.locator('[data-track-row-album]')).toHaveText('Fixture Release')
    await expectOrder(like, download, duration, menu)
    await expect(menu).toBeEnabled()
    if (width <= 640) {
      await expect(first.locator('[data-track-row-album]')).toBeHidden()
      expect(Math.abs((await download.boundingBox())!.y - (await menu.boundingBox())!.y)).toBeLessThanOrEqual(1)
      expect((await menu.boundingBox())!.x + (await menu.boundingBox())!.width).toBeLessThanOrEqual(width)
    }
    await page.screenshot({ path: info.outputPath(`playlist-${theme}-${locale}.png`) })
  })
}
