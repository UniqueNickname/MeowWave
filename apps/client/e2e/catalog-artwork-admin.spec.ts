import { Buffer } from 'node:buffer'
import { expect, test } from '@playwright/test'

for (const { role, theme, width } of [
  { role: 'admin', theme: 'dark', width: 1360 },
  { role: 'admin', theme: 'light', width: 480 },
  { role: 'user', theme: 'dark', width: 1000 },
]) {
  test(`catalog artwork: ${role}, ${theme}, ${width}`, async ({ page }, info) => {
    await page.addInitScript(({ role, theme }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', 'en')
      const artist = { id: '00000000-0000-4000-8000-000000000001', name: 'Fixture Artist' }
      const cover = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jqlsAAAAASUVORK5CYII='
      let selected: string | null = null
      let locked = false
      let revision = 0
      const previewUrl = 'https://cdn-images.dzcdn.net/images/artist/exact-artist/500x500-000000-80-0-0.jpg'
      const options = [
        { choice: 'deezer_artist', variant: 'thumbnail', max_pixels: 256, preview_url: previewUrl },
        ...['monochrome_artist', 'netease_artist', 'bandcamp_artist'].map(choice => ({ choice, variant: 'thumbnail', max_pixels: 256 })),
      ]
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: { url?: string; localOnly?: boolean; choice?: string; change?: { edit: { operation: string; choice?: string; locked?: boolean } } }) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return { id: 'fixture-user', username: 'Listener', role, status: 'active', version: 1 }
          if (name === 'followed_artists') return [artist]
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          if (name === 'download_queue') return []
          if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendations' || name === 'recommendation_cached') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'catalog_artwork') return cover
          if (name === 'catalog_artwork_override') return { artwork: selected ? cover : null, locked }
          if (name === 'catalog_artwork_admin_preview') {
            if (theme === 'dark' && args?.choice === 'deezer_artist') throw new Error('Deezer preview unavailable')
            return cover
          }
          if (name === 'discovery_artwork' && args?.url === previewUrl && !args.localOnly) return cover
          if (name === 'catalog_artwork_admin_read') return { selected, locked, revision, options }
          if (name === 'catalog_artwork_admin_write') {
            const edit = args?.change?.edit
            if (edit?.operation === 'select') selected = edit.choice ?? null
            if (edit?.operation === 'set_lock') locked = Boolean(edit.locked)
            if (edit?.operation === 'reset') {
              selected = null
              locked = false
            }
            return { selected, locked, revision: ++revision, options }
          }
          if (name === 'catalog_artwork_admin_upload') {
            selected = 'upload'
            return { selected, locked, revision: ++revision, options }
          }
          return null
        },
        transformCallback() { return 0 },
      })
    }, { role, theme })
    await page.setViewportSize({ width, height: 920 })
    await page.goto('/')
    await page.getByRole('button', { name: 'Fixture Artist', exact: true }).click()
    const actions = page.getByRole('button', { name: 'More actions for Fixture Artist' })
    const header = page.locator('#workspace-heading').locator('..')
    await expect(header.getByRole('button', { name: 'Change artwork' })).toHaveCount(0)
    await expect(page.locator('header').filter({ has: page.locator('#workspace-heading') }).locator('img')).toBeVisible()
    await expect(page.getByRole('button', { name: 'Open radio', exact: true })).toHaveCount(0)
    await actions.focus()
    await page.keyboard.press('ArrowDown')
    await expect(page.getByRole('menuitem', { name: 'Open radio' })).toBeFocused()
    const edit = page.getByRole('menuitem', { name: 'Change artwork' })
    if (role !== 'admin') {
      await expect(edit).toHaveCount(0)
      await page.keyboard.press('Escape')
      await expect(actions).toBeFocused()
      return
    }
    await page.screenshot({ path: info.outputPath('catalog-artwork-menu.png') })
    await edit.click()
    const dialog = page.getByRole('dialog', { name: 'Artwork', exact: true })
    const preview = dialog.getByRole('button', { name: /Deezer · artist/ })
    await expect(preview).toBeEnabled()
    await expect.poll(() => preview.locator('img').evaluate((image: HTMLImageElement) => image.naturalWidth)).toBeGreaterThan(0)
    const upload = dialog.getByRole('button', { name: /Upload an image/ })
    await expect(upload.locator('svg')).toBeVisible()
    const automatic = dialog.getByRole('button', { name: /Automatic artwork/ })
    await expect(automatic).toBeVisible()
    await expect(dialog.getByRole('button', { name: /NetEase Cloud Music · artist/ })).toBeVisible()
    await expect(dialog.getByRole('button', { name: /Bandcamp · artist/ })).toBeVisible()
    await dialog.getByRole('button', { name: /Monochrome · artist/ }).click()
    await expect(dialog.getByText('Selected: Monochrome · artist')).toBeVisible()
    const lock = dialog.getByRole('switch', { name: 'Lock automatic replacement' })
    await lock.click()
    await expect(lock).toHaveAttribute('aria-checked', 'true')
    const chooserPromise = page.waitForEvent('filechooser')
    await upload.click()
    const chooser = await chooserPromise
    await chooser.setFiles({
      name: 'cover.png', mimeType: 'image/png', buffer: Buffer.from(
        'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jqlsAAAAASUVORK5CYII=', 'base64',
      ),
    })
    await expect(dialog.getByText('Selected: Your upload')).toBeVisible()
    await page.screenshot({ path: info.outputPath('catalog-artwork-editor.png') })
    await automatic.click()
    await expect(lock).toHaveAttribute('aria-checked', 'false')
    await dialog.getByRole('button', { name: 'Done' }).click()
    await expect(dialog).toHaveCount(0)
    await expect(actions).toBeFocused()
  })
}
