import { Buffer } from 'node:buffer'
import { expect, test } from '@playwright/test'

const tinyPng = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/nQAAAABJRU5ErkJggg=='
for (const fixture of [
  { width: 1360, locale: 'en', choose: 'Choose image', reset: 'Restore default', track: 'Track artwork while playing', collection: 'Playlist or album artwork' },
  { width: 530, locale: 'ru', choose: 'Выбрать изображение', reset: 'Вернуть стандартный фон', track: 'Обложка трека при воспроизведении', collection: 'Обложка плейлиста или альбома' },
]) {
  test(`device background settings ${fixture.locale}`, async ({ page }, info) => {
    await page.setViewportSize({ width: fixture.width, height: 900 })
    await page.addInitScript(({ locale, tinyPng }) => {
      localStorage.setItem('meowwave.theme', 'dark')
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: { image?: string }) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0' }
          if (name === 'auth_profile') return { id: 'fixture-user', username: 'Listener', status: 'active', role: 'user', version: 1 }
          if (name === 'catalog_artwork') return `data:image/png;base64,${tinyPng}`
          if (name === 'ambient_background_read') return sessionStorage.getItem('fixture-image')
          if (name === 'ambient_background_save') {
            const image = `data:image/png;base64,${args?.image}`
            sessionStorage.setItem('fixture-image', image)
            return image
          }
          if (name === 'ambient_background_clear') sessionStorage.removeItem('fixture-image')
          if (name === 'followed_artists' || name === 'download_queue' || name.endsWith('_conflicts')) return []
          if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendations' || name === 'recommendation_cached') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
          if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          return null
        },
        transformCallback() { return 0 },
      })
    }, { ...fixture, tinyPng })
    async function general() {
      await page.locator('#open-settings').click()
      await page.locator('#open-general-settings').click()
    }
    await page.goto('/')
    await general()
    const panel = page.locator('section[aria-labelledby="background-heading"]')
    const track = panel.getByRole('switch', { name: fixture.track })
    const collection = panel.getByRole('switch', { name: fixture.collection })
    await expect(track).toHaveAttribute('aria-checked', 'true')
    await expect(collection).toHaveAttribute('aria-checked', 'true')
    const restore = panel.getByRole('button', { name: fixture.reset })
    await expect(restore).toBeEnabled()
    await restore.click()
    await expect(track).toHaveAttribute('aria-checked', 'false')
    await expect(collection).toHaveAttribute('aria-checked', 'false')
    await expect(restore).toBeDisabled()
    await expect(page.locator('[data-ambient-background] img').last()).toHaveAttribute('src', /ambient-aurora/)
    await track.click()
    await collection.click()
    const picking = page.waitForEvent('filechooser')
    await panel.getByRole('button', { name: fixture.choose }).click()
    await (await picking).setFiles({ name: 'wallpaper.png', mimeType: 'image/png', buffer: Buffer.from(tinyPng, 'base64') })
    await expect(panel.locator('img')).toHaveCount(1)
    await expect(page.locator('[data-ambient-background] img').last()).toHaveAttribute('src', `data:image/png;base64,${tinyPng}`)
    await track.click()
    await collection.click()
    await expect(track).toHaveAttribute('aria-checked', 'false')
    await expect(collection).toHaveAttribute('aria-checked', 'false')
    await page.screenshot({ path: info.outputPath(`background-${fixture.locale}.png`), fullPage: true })
    await page.reload()
    if (await panel.count() === 0) await general()
    await expect(track).toHaveAttribute('aria-checked', 'false')
    await expect(collection).toHaveAttribute('aria-checked', 'false')
    await expect(panel.locator('img')).toHaveCount(1)
    await panel.getByRole('button', { name: fixture.reset }).click()
    await expect(panel.locator('img')).toHaveCount(0)
    expect(await page.locator('main').first().evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
    await collection.click()
    await page.evaluate(() => { location.hash = '#/album/00000000-0000-4000-8000-000000000013?title=Album' })
    await expect(page.locator('[data-ambient-background] img').last()).toHaveAttribute('src', `data:image/png;base64,${tinyPng}`)
    await page.evaluate(() => { location.hash = '#/' })
    await expect(page.locator('[data-ambient-background] img').last()).toHaveAttribute('src', /ambient-aurora/)
  })
}
