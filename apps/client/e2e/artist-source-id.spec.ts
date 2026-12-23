import { expect, test } from '@playwright/test'

const scenarios = [
  { route: 'discovery/artist/ne-b-37231059', id: 'ne-b-37231059', number: '37231059', provider: 'NetEase Cloud Music', clipboard: true, theme: 'dark', locale: 'ru', width: 1866 },
  { route: 'discovery/artist/mc-b-153555933190950912', id: 'mc-b-153555933190950912', number: '153555933190950912', provider: 'Monochrome', clipboard: false, theme: 'light', locale: 'en', width: 390 },
  { route: 'discovery/artist/121146382', id: '121146382', number: '121146382', provider: 'Deezer', clipboard: true, theme: 'dark', locale: 'en', width: 1000 },
  { route: 'artist/00000000-0000-4000-8000-000000000071', id: '00000000-0000-4000-8000-000000000071', number: '', provider: '', clipboard: true, theme: 'dark', locale: 'en', width: 1000 },
  { route: 'discovery/artist/kh-b-demo', id: 'kh-b-demo', number: '', provider: '', clipboard: true, theme: 'dark', locale: 'en', width: 1000 },
  { route: 'discovery/artist/ne-b-42', id: 'ne-b-43', number: '', provider: '', clipboard: true, theme: 'dark', locale: 'en', width: 1000 },
]
for (const scenario of scenarios) {
  test(`artist source ID: ${scenario.route}`, async ({ page }, info) => {
    await page.setViewportSize({ width: scenario.width, height: scenario.width === 1866 ? 900 : 850 })
    await page.addInitScript(({ id, clipboard, theme, locale }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      const artist = { id, name: 'Fixture Artist' }
      const base = { items: [], next_cursor: null, cached: false }
      Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: {
          async writeText(value: string) {
            if (!clipboard) throw new Error('Clipboard denied')
            Reflect.set(window, 'testArtistSourceClipboard', value)
          },
        },
      })
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return { status: 'active', username: 'Listener', id: 'demo', role: 'user', version: 1 }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'playlist_page' || name === 'catalog_page') return base
          if (name === 'catalog_artist_profile') return artist
          if (name === 'download_inventory_snapshot') return { revision: 'initial', items: [] }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          if (name === 'catalog_discovery') return { artists: [artist], albums: [], tracks: [], partial: false, next_offset: null }
          return null
        },
        transformCallback() { return 0 },
      })
    }, scenario)
    await page.goto(`/#/${scenario.route}?title=Fixture%20Artist`)
    const ru = scenario.locale === 'ru'
    const menuName = ru ? 'Действия для «Fixture Artist»' : 'More actions for Fixture Artist'
    const copyName = ru ? 'Скопировать ID источника' : 'Copy source ID'
    if (scenario.route.startsWith('discovery/')) await expect(page.locator('#catalog-discovery')).toHaveAttribute('aria-busy', 'false')
    if (scenario.width === 1866) {
      const expand = page.getByRole('button', { name: 'Развернуть медиатеку' })
      if (await expand.isVisible()) await expand.click()
    }
    const trigger = page.getByRole('button', { name: menuName, exact: true })
    await trigger.click()
    if (scenario.width === 1866) {
      const menu = page.locator('[data-context-menu="artist"]')
      await expect(menu).toBeVisible()
      await expect(menu.locator('[data-context-menu-header]')).toContainText('Fixture Artist')
      await expect.poll(async () => Math.round((await menu.boundingBox())!.width)).toBe(334)
      const anchor = (await trigger.boundingBox())!
      await expect.poll(async () => Math.round((await menu.boundingBox())!.x)).toBe(Math.round(anchor.x + anchor.width + 2 - 334))
      await page.keyboard.press('Escape')
      await expect(menu).toHaveCount(0)
      await expect(trigger).toBeFocused()
      await trigger.click()
    }
    const copy = page.getByRole('menuitem', { name: copyName, exact: true })
    if (!scenario.number) {
      await expect(copy).toHaveCount(0)
      expect(await page.evaluate(() => Reflect.get(window, 'testArtistSourceClipboard'))).toBeUndefined()
      return
    }
    await expect(copy).toBeVisible()
    if (scenario.locale === 'ru') await page.screenshot({ path: info.outputPath('copy-source-id-menu.png'), animations: 'disabled' })
    await copy.click()
    if (scenario.clipboard) {
      await expect(page.getByText(`${scenario.provider} · ${scenario.number}`, { exact: false })).toBeVisible()
      expect(await page.evaluate(() => Reflect.get(window, 'testArtistSourceClipboard'))).toBe(scenario.number)
    } else {
      const fallback = page.getByRole('dialog', { name: 'Source ID', exact: true })
      const field = fallback.getByRole('textbox', { name: `Artist ID: ${scenario.provider}` })
      await expect(field).toHaveValue(scenario.number)
      await expect(field).toHaveAttribute('readonly', '')
      await fallback.screenshot({ path: info.outputPath('copy-source-id-fallback.png') })
      await page.keyboard.press('Escape')
      await expect(fallback).toHaveCount(0)
      await expect(page.getByRole('button', { name: menuName, exact: true })).toBeFocused()
    }
  })
}
