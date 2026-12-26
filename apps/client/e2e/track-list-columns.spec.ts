import type { Locator } from '@playwright/test'
import { expect, test } from '@playwright/test'

async function expectOrder(...elements: Locator[]) {
  const boxes = await Promise.all(elements.map(element => element.boundingBox()))
  for (const box of boxes) expect(box).not.toBeNull()
  for (let i = 1; i < boxes.length; i += 1) {
    expect(boxes[i - 1]!.x + boxes[i - 1]!.width).toBeLessThanOrEqual(boxes[i]!.x + 1)
  }
}

async function expectInline(...elements: Locator[]) {
  const boxes = await Promise.all(elements.map(element => element.boundingBox()))
  const centers = boxes.map((box) => {
    expect(box).not.toBeNull()
    return box!.y + box!.height / 2
  })
  expect(Math.max(...centers) - Math.min(...centers)).toBeLessThanOrEqual(1)
}

async function expectCenteredDuration(like: Locator, duration: Locator, menu: Locator) {
  const left = (await like.boundingBox())!
  const right = (await menu.boundingBox())!
  const center = await duration.evaluate((element) => {
    const range = document.createRange()
    range.selectNodeContents(element)
    const rect = range.getBoundingClientRect()
    return rect.x + rect.width / 2
  })
  const midpoint = (left.x + left.width / 2 + right.x + right.width / 2) / 2
  expect(Math.abs(center - midpoint)).toBeLessThanOrEqual(1)
}

const listId = '00000000-0000-4000-8000-000000000012'
const albumId = '00000000-0000-4000-8000-000000000013'
const title = 'Fixture Track with a very long title — Длинное название в узком окне'

for (const { theme, locale, width, touch } of [
  { theme: 'dark', locale: 'en', width: 1360, touch: false },
  { theme: 'dark', locale: 'ru', width: 1866, touch: false },
  { theme: 'light', locale: 'ru', width: 320, touch: false },
  { theme: 'light', locale: 'en', width: 390, touch: true },
]) {
  test.describe(touch ? 'touch pointer' : `mouse at ${width}px`, () => {
    test.use({ hasTouch: touch })
    test(`aligns actions and omits the album column only inside releases (${theme}, ${locale}, ${width}px)`, async ({ page }, info) => {
      // The wide desktop case additionally opens/closes the playback panel
      // and takes extra layout screenshots; assertions retain their timeouts.
      if (width === 1866) test.setTimeout(30_000)
      await page.setViewportSize({ width, height: width === 1866 ? 900 : 850 })
      await page.addInitScript(({ theme, locale, title, listId, albumId }) => {
        localStorage.setItem('meowwave.theme', theme)
        localStorage.setItem('meowwave.locale', locale)
        const artist = { id: 'artist', name: 'Fixture Artist' }
        const album = { id: albumId, title: 'Fixture Release', type: 'album', release_date: '2024', artists: [artist] }
        const tracks = [title, 'Pending fixture track', 'Available fixture track', 'Lossless fixture track', 'MP3 fixture track', 'Legacy fixture track', 'AAC fixture track'].map((name, index) => ({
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
            if (command === 'download_inventory_snapshot') {
              if (args?.reconcile) return { revision: 'fixture', unavailable_ids: [] }
              return {
                revision: 'fixture',
                items: [0, 3, 4, 5, 6].map((index) => {
                  const track = tracks[index]!
                  const format = index === 3 ? 'flac' : index === 6 ? 'aac' : 'mp3'
                  return { recording_id: track.id, title: track.title, duration_ms: 182_000, size_bytes: 100,
                    file_details: index === 5 ? null : {
                      delivery: 'direct', origin: null,
                      audio: { container: format, codec: format, bitrate: index === 0 ? 320_000 : index === 3 ? 840_000 : 128_000, sample_rate: 44_100, bit_depth: index === 3 ? 16 : null },
                    } }
                }),
              }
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
      if (width === 1866) {
        const expand = page.getByRole('button', { name: 'Развернуть медиатеку' })
        if (await expand.isVisible()) await expand.click()
        await expect.poll(async () => Math.round((await page.locator('[data-library-layout] > main').boundingBox())!.width)).toBe(1542)
      }
      await page.evaluate((hash) => { location.hash = hash }, `#/album/${albumId}?title=Fixture%20Release`)
      const rows = page.locator('[data-track-row]')
      const list = page.locator('[data-track-list]').filter({ has: page.getByText(title, { exact: true }) })
      await expect(rows).toHaveCount(7)
      await expect(list.locator('[data-track-list-album], [data-track-row-album]')).toHaveCount(0)
      const first = rows.first()
      const like = first.getByRole('button', { name: locale === 'ru' ? `Лайк: ${title}` : `Like ${title}`, exact: true })
      const download = first.getByRole('button', { name: locale === 'ru' ? `«${title}» скачана: MP3, 320 кбит/с` : `${title} downloaded: MP3, 320 kbps`, exact: true })
      const menu = first.getByRole('button', { name: locale === 'ru' ? `Действия для «${title}»` : `More actions for ${title}`, exact: true })
      const duration = first.locator('[data-track-row-duration]')
      await expect(like).toHaveAttribute('aria-pressed', 'true')
      await expect(duration).toHaveText('3:02')
      // Some lists request a smaller custom actions column (e.g. radio).
      // It must never undercut the space needed by a quality badge and a like button.
      await list.evaluate(element => (element as HTMLElement).style.setProperty('--track-list-actions', '6rem'))
      await expectOrder(download, like, duration, menu)
      await expectCenteredDuration(like, duration, menu)
      await expectInline(download, like, menu)
      await expect(download).toHaveText('MP3 320')
      await expect(download).toHaveAttribute('title', locale === 'ru' ? 'Отличное' : 'Excellent')
      const lossless = rows.nth(3).locator('[data-track-download-row]')
      const average = rows.nth(4).locator('[data-track-download-row]')
      const aac = rows.nth(6)
      const aacDownload = aac.locator('[data-track-download-row]')
      await expect(lossless.locator('[data-track-download-quality]')).toHaveText('FLAC')
      await expect(lossless).toHaveAttribute('title', locale === 'ru' ? 'CD, без потерь' : 'CD, lossless')
      await expect(average.locator('[data-track-download-quality]')).toHaveText('MP3 128')
      await expect(average).toHaveAttribute('title', locale === 'ru' ? 'Среднее' : 'Average')
      await expect(aacDownload.locator('[data-track-download-quality]')).toHaveText('AAC 128')
      await expect(aacDownload).toHaveAttribute('title', locale === 'ru' ? 'Хорошее' : 'Good')
      await expectInline(aacDownload, aac.locator('[data-track-row-action="like"]'))
      if (!touch) {
        const badge = download.locator('[data-track-download-quality]')
        await page.mouse.move(1, 1)
        await expect(badge).not.toHaveCSS('color', 'rgb(89, 216, 147)')
        await first.locator('strong, [data-track-row-duration]').last().hover()
        await expect(badge).toHaveCSS('color', 'rgb(89, 216, 147)')
        await expect(badge).toHaveCSS('background-color', 'rgb(8, 8, 10)')
        await expect(badge).toHaveCSS('padding-inline-start', '6px')
        await expect(badge).toHaveCSS('padding-block-start', '2px')
        await lossless.hover()
        await expect(lossless.locator('[data-track-download-quality]')).toHaveCSS('color', 'rgb(132, 101, 192)')
        await average.hover()
        await expect(average.locator('[data-track-download-quality]')).toHaveCSS('color', 'rgb(252, 131, 73)')
        await aacDownload.hover()
        await expect(aacDownload.locator('[data-track-download-quality]')).toHaveCSS('color', 'rgb(237, 189, 75)')
        await download.hover()
        await page.screenshot({ path: info.outputPath(`quality-${theme}-${locale}.png`) })
        await page.mouse.move(1, 1)
        await expect(badge).not.toHaveCSS('color', 'rgb(89, 216, 147)')
      }
      const legacy = rows.nth(5).locator('[data-track-download-row]')
      await expect(legacy.locator('svg.lucide-check')).toBeVisible()
      await expect(legacy).toHaveAttribute('title', '')
      await expect(legacy.locator('[data-track-download-quality]')).toHaveCount(0)
      const pendingLabel = locale === 'ru' ? 'Скачивание «Pending fixture track»' : 'Downloading Pending fixture track'
      const spinner = rows.nth(1).getByRole('button', { name: pendingLabel })
      await expect(spinner).toHaveAttribute('aria-busy', 'true')
      await expect(spinner).toBeDisabled()
      const idle = rows.nth(2)
      const idleLike = idle.getByRole('button', { name: locale === 'ru' ? 'Лайк: Available fixture track' : 'Like Available fixture track' })
      const idleDownload = idle.getByRole('button', { name: locale === 'ru' ? 'Скачать «Available fixture track»' : 'Download Available fixture track' })
      await expect(idleDownload).toBeEnabled()
      await page.mouse.move(1, 1)
      for (const control of [like, download, spinner]) await expect(control).not.toHaveCSS('opacity', '0')
      expect(await page.evaluate(() => matchMedia('(hover: hover) and (pointer: fine)').matches)).toBe(!touch)
      await expect(idleLike).toHaveCSS('opacity', touch ? '1' : '0')
      await expect(idleDownload).toHaveCSS('opacity', touch ? '1' : '0')
      if (!touch) {
        await idle.hover()
        await expect(idleLike).toHaveCSS('opacity', '1')
        await expect(idleDownload).toHaveCSS('opacity', '1')
        await page.mouse.move(1, 1)
        await expect(idleDownload).toHaveCSS('opacity', '0')
        await idleLike.focus()
        await expect(idleLike).toHaveCSS('opacity', '1')
        await expect(idleDownload).toHaveCSS('opacity', '1')
      }

      await download.focus()
      await page.keyboard.press('Tab')
      await expect(like).toBeFocused()
      await page.keyboard.press('Tab')
      await expect(menu).toBeFocused()
      if (width > 640) await menu.press('Enter')
      else await menu.click()
      await expect(page.getByRole('dialog').filter({ hasText: title })).toBeVisible()
      await page.keyboard.press('Escape')
      await expect(page.getByRole('dialog').filter({ hasText: title })).toHaveCount(0)
      await page.screenshot({ path: info.outputPath(`album-${theme}-${locale}.png`) })
      if (width === 1866) {
        await page.locator('#toggle-playback-panel').click()
        await expect(page.locator('#playback-panel')).toBeVisible()
        await expect.poll(async () => Math.round((await page.locator('[data-library-layout] > main').boundingBox())!.width)).toBe(1088)
        await page.screenshot({ path: info.outputPath('album-queue.png') })
        await page.locator('#toggle-playback-panel').click()
        await expect.poll(async () => Math.round((await page.locator('[data-library-layout] > main').boundingBox())!.width)).toBe(1542)
      }

      if (width > 640) {
        const heading = await list.locator('[data-track-list-duration]').boundingBox()
        const cell = await duration.boundingBox()
        expect(heading).not.toBeNull()
        expect(cell).not.toBeNull()
        expect(Math.abs(heading!.x - cell!.x)).toBeLessThanOrEqual(1)
      }

      await page.evaluate((hash) => { location.hash = hash }, `#/playlist/${listId}`)
      await expect(page.getByRole('heading', { name: 'Fixture Playlist' })).toBeVisible()
      await expect(rows).toHaveCount(7)
      await expect(list.locator('[data-track-list-album]')).toHaveText(locale === 'ru' ? 'Альбом' : 'Album')
      await expect(first.locator('[data-track-row-album]')).toHaveText('Fixture Release')
      await expectOrder(download, like, duration, menu)
      await expectCenteredDuration(like, duration, menu)
      await expectInline(download, like, menu)
      await expect(menu).toBeEnabled()
      await expect(download).toHaveText('MP3 320')
      await download.click()
      const removal = page.getByRole('dialog').filter({ hasText: locale === 'ru' ? 'Что сделать со скачанным файлом?' : 'What to do with the downloaded file?' })
      await expect(removal).toBeVisible()
      await removal.getByRole('button', { name: locale === 'ru' ? 'Оставить' : 'Keep' }).click()
      await expect(removal).toHaveCount(0)
      await expect(download).toHaveText('MP3 320')
      await expect(rows.nth(3).locator('[data-track-download-quality]')).toHaveText('FLAC')
      if (width <= 640) {
        await expect(first.locator('[data-track-row-album]')).toBeHidden()
        expect(Math.abs((await download.boundingBox())!.y - (await menu.boundingBox())!.y)).toBeLessThanOrEqual(1)
        expect((await menu.boundingBox())!.x + (await menu.boundingBox())!.width).toBeLessThanOrEqual(width)
      }
      await page.screenshot({ path: info.outputPath(`playlist-${theme}-${locale}.png`) })
    })
  })
}
