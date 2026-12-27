import { expect, test } from '@playwright/test'

for (const variant of [
  { width: 1866, locale: 'en', theme: 'dark', role: 'admin', title: 'Sources', device: 'On this device', global: 'For everyone', policyTitle: 'Data sources', saved: 'Settings saved' },
  { width: 750, locale: 'ru', theme: 'light', role: 'admin', title: 'Источники', device: 'На этом устройстве', global: 'Для всех', policyTitle: 'Источники данных', saved: 'Настройки источников сохранены' },
  { width: 750, locale: 'en', theme: 'light', role: 'user', title: 'Sources', device: 'On this device', global: 'For everyone', policyTitle: 'Data sources', saved: '' },
]) {
  test(`data source policy: ${variant.role}, ${variant.locale}, ${variant.theme}`, async ({ page }, info) => {
    await page.addInitScript(({ locale, theme, role }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      const account = { id: 'fixture-user', username: 'Listener', role, status: 'active', version: 1 }
      const effective = [
        { operation: 'metadata', source: 'musicbrainz', enabled: true, priority: 100 },
        { operation: 'metadata', source: 'deezer', enabled: false, priority: 100 },
        { operation: 'artwork', source: 'cover_art_archive', enabled: true, priority: 100 },
        ...['youtube', 'soundcloud', 'bandcamp', 'netease', 'hitmos_fm'].flatMap((source, i) => [
          { operation: 'playback', source, enabled: true, priority: 100 + i },
          { operation: 'download', source, enabled: true, priority: 100 + i },
        ]),
        { operation: 'download', source: 'monochrome', enabled: true, priority: 0 },
        { operation: 'download', source: 'flacora', enabled: true, priority: 1 },
        { operation: 'lyrics', source: 'lrclib', enabled: true, priority: 100 },
      ]
      const registry = effective.map(rule => ({
        id: rule.source,
        admissions: [{ operation: rule.operation, surface: 'server' }],
        declared_domains: [`${rule.source}.example`],
      }))
      let rules: typeof effective = []
      const hitmos_hosts = ['hitmos.fm', 'rus.hitmos.fm', 'hitmo.net']
      let hitmos_mirrors = hitmos_hosts.slice(0, 2)
      let version = 1
      let reads = 0
      let writes = 0
      Reflect.set(window, 'sourceReadCount', () => reads)
      Reflect.set(window, 'sourceWriteCount', () => writes)
      Reflect.set(window, 'changeSourceVersion', () => ++version)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: { change?: { version: number; rules: typeof rules; hitmos_mirrors?: string[] }; requestId?: string }) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return account
          if (name === 'music_source_settings') return {
            scope_token: 'fixture',
            policy: { playback: {}, download: {} },
            invalid_policy: false,
            providers: [{
              definition: {
                id: 'youtube', source: 'youtube', display_key: 'youtube', runtime: 'yt_dlp',
                windows: ['search', 'stream', 'download'], storage: [], android: [],
                declared_domains: [], observation_coverage: 'unknown', default_automatic: true,
              },
              check_supported: true, last_check: null, last_search_error: null,
            }, {
              definition: {
                id: 'flacora', source: 'flacora', display_key: 'flacora', runtime: 'native',
                windows: ['search', 'download'], storage: [], android: [],
                declared_domains: [], observation_coverage: 'unknown', default_automatic: true,
              },
              check_supported: false, last_check: null, last_search_error: null,
            }, {
              definition: {
                id: 'monochrome', source: 'monochrome', display_key: 'monochrome', runtime: 'native',
                windows: ['search', 'download'], storage: [], android: [],
                declared_domains: [], observation_coverage: 'unknown', default_automatic: true,
              },
              check_supported: false, last_check: null, last_search_error: null,
            }],
            observed_domains: [],
          }
          if (name === 'source_policy_admin_check_mirror') return 200
          if (name === 'source_policy_admin_read') {
            reads++
            return { version, registry, rules, hitmos_hosts, hitmos_mirrors, effective: effective.map((rule) => {
              const override = rules.find(saved => saved.source === rule.source && saved.operation === rule.operation)
              return override ? { ...override, enabled: rule.enabled && override.enabled } : rule
            }) }
          }
          if (name === 'source_policy_admin_write') {
            writes++
            if (args?.change?.version !== version) throw new Error('SYNC_CONFLICT')
            if (!args.requestId) throw new Error('VALIDATION')
            hitmos_mirrors = args.change.hitmos_mirrors ?? hitmos_mirrors
            rules = structuredClone(args.change.rules)
            return { version: ++version }
          }
          if (name === 'followed_artists' || name === 'download_queue') return []
          if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendations' || name === 'recommendation_cached') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
          if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          return null
        },
        transformCallback() { return 0 },
      })
    }, variant)
    await page.setViewportSize({ width: variant.width, height: 900 })
    await page.goto('/')
    if (variant.width === 1866) {
      const expand = page.getByRole('button', { name: 'Expand your library' })
      if (await expand.isVisible()) await expand.click()
    }
    await page.locator('#open-settings').click()
    if (variant.width === 1866) {
      await expect(page.locator('#open-source-settings')).toBeVisible()
      await page.screenshot({ path: info.outputPath('settings-directory.png') })
    }
    await expect(page.locator('#open-central-source-settings')).toHaveCount(0)
    await page.locator('#open-source-settings').click()
    await expect(page).toHaveURL(/#\/settings\/sources$/)
    await expect(page.getByRole('heading', { name: variant.title, exact: true })).toBeVisible()
    const localToggle = page.locator('#source-youtube-playback')
    await expect(localToggle).toHaveAttribute('aria-checked', 'true')
    await expect(page.locator('#source-flacora-download')).toHaveAttribute('aria-checked', 'true')
    await expect(page.locator('#source-flacora-playback')).toHaveCount(0)
    await expect(page.locator('#source-monochrome-download')).toHaveAttribute('aria-checked', 'true')
    await expect(page.locator('#source-monochrome-playback')).toHaveCount(0)
    if (variant.width === 1866) {
      await page.locator('#open-source-diagnostics').click()
      await page.getByRole('button', { name: 'Flacora', exact: true }).click()
      await expect(page.getByText(/Flacora extensions.*FLAC/)).toBeVisible()
      await page.screenshot({ path: info.outputPath('flacora-source.png'), fullPage: true })
      await page.locator('#back-source-priority').click()
    }
    expect(await page.evaluate(() => Reflect.get(window, 'sourceReadCount')())).toBe(0)
    const device = page.getByRole('tab', { name: variant.device })
    const global = page.getByRole('tab', { name: variant.global })
    if (variant.role !== 'admin') {
      await expect(global).toHaveCount(0)
      await page.evaluate(() => { location.hash = '/settings/data-sources' })
      await expect(page).toHaveURL(/#\/settings\/sources$/)
      await expect(localToggle).toBeVisible()
      await expect(global).toHaveCount(0)
      expect(await page.evaluate(() => Reflect.get(window, 'sourceReadCount')())).toBe(0)
      return
    }
    await localToggle.click()
    await expect(localToggle).toHaveAttribute('aria-checked', 'false')
    await device.focus()
    await page.keyboard.press('ArrowRight')
    await expect(global).toBeFocused()
    await expect(global).toHaveAttribute('aria-selected', 'true')
    await expect(page).toHaveURL(/#\/settings\/sources\?scope=global$/)
    await expect(localToggle).toBeHidden()
    const metadata = page.locator('section[aria-labelledby="central-source-metadata-title"]')
    const handle = metadata.locator('#central-source-deezer-metadata-reorder')
    const toggled = metadata.locator('#central-source-deezer-metadata')
    const save = page.locator('#save-central-source-policy')
    await expect(toggled).toHaveAttribute('aria-checked', 'true')
    await expect(handle).toBeEnabled()
    await handle.focus()
    await page.keyboard.press('Home')
    await expect(handle).toBeFocused()
    await expect(metadata.getByRole('listitem').first()).toContainText('Deezer')
    await page.keyboard.press('End')
    await expect(metadata.getByRole('listitem').last()).toContainText('Deezer')
    await handle.scrollIntoViewIfNeeded()
    const origin = (await handle.boundingBox())!
    const target = (await metadata.getByRole('listitem').first().boundingBox())!
    const otherList = (await page.locator('#central-source-artwork-title').boundingBox())!
    async function dragTo(x: number, y: number, cancel = false) {
      await page.mouse.move(origin.x + origin.width / 2, origin.y + origin.height / 2)
      await page.mouse.down()
      await page.mouse.move(x, y, { steps: 4 })
      if (cancel) await page.keyboard.press('Escape')
      await page.mouse.up()
    }
    await dragTo(otherList.x + 10, otherList.y + 10)
    await expect(metadata.getByRole('listitem').last()).toContainText('Deezer')
    await dragTo(target.x + 15, target.y + target.height / 2, true)
    await expect(metadata.getByRole('listitem').last()).toContainText('Deezer')
    await dragTo(target.x + 15, target.y + target.height / 2)
    await expect(metadata.getByRole('listitem').first()).toContainText('Deezer')
    await toggled.click()
    await expect(toggled).toHaveAttribute('aria-checked', 'false')
    await device.click()
    await expect(localToggle).toHaveAttribute('aria-checked', 'false')
    await global.click()
    await expect(toggled).toHaveAttribute('aria-checked', 'false')
    expect(await page.evaluate(() => Reflect.get(window, 'sourceReadCount')())).toBe(1)
    expect(await page.evaluate(() => Reflect.get(window, 'sourceWriteCount')())).toBe(0)
    const mirrors = page.locator('#hitmos-mirrors')
    await mirrors.locator('li').first().locator('button').first().click()
    await expect(mirrors).toContainText('HTTP 200')
    await mirrors.locator('li').last().locator('button').last().click()
    await mirrors.getByRole('button', { name: /^(Add|Добавить) hitmo\.net$/ }).click()
    await mirrors.locator('li').last().locator('button').nth(1).click()
    await expect(mirrors.locator('strong').first()).toHaveText('hitmo.net')
    await mirrors.screenshot({ path: info.outputPath('mirrors.png') })
    await save.click()
    await expect(page.getByRole('status').filter({ hasText: variant.saved })).toBeVisible()
    await expect(metadata.getByRole('listitem').first()).toContainText('Deezer')
    await expect(mirrors.locator('strong')).toHaveText(['hitmo.net', 'hitmos.fm'])
    await page.locator('#settings-directory-back').click()
    await page.evaluate(() => { location.hash = '/settings/data-sources' })
    await expect(page).toHaveURL(/#\/settings\/sources\?scope=global$/)
    await expect(toggled).toHaveAttribute('aria-checked', 'false')
    await expect(metadata.getByRole('listitem').first()).toContainText('Deezer')
    await toggled.click()
    await page.evaluate(() => Reflect.get(window, 'changeSourceVersion')())
    await save.click()
    await expect(page.getByRole('alert')).toBeVisible()
    await expect(save).toBeDisabled()
    const writes = await page.evaluate(() => Reflect.get(window, 'sourceWriteCount')())
    await page.locator('#reload-central-source-policy').click()
    await expect(page.getByRole('alert')).toHaveCount(0)
    await expect(toggled).toHaveAttribute('aria-checked', 'false')
    expect(await page.evaluate(() => Reflect.get(window, 'sourceWriteCount')())).toBe(writes)
    await page.locator('summary').filter({ hasText: 'MusicBrainz' }).click()
    await expect(page.getByText('musicbrainz.example')).toBeVisible()
    expect(await page.locator('main').first().evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
    await page.locator("#workspace-heading").scrollIntoViewIfNeeded()
    await page.locator('main').first().evaluate(el => { el.scrollTop = 0 })
    await page.screenshot({ path: info.outputPath('central-source-policy.png'), fullPage: true, animations: 'disabled' })
    await device.click()
    await expect(localToggle).toBeVisible()
    await page.screenshot({ path: info.outputPath('device-source-policy.png'), fullPage: true })
    await global.click()
    if (variant.locale === "ru") {
      await page.setViewportSize({ width: 320, height: 540 })
      const content = page.getByRole("region", { name: variant.policyTitle, exact: true })
      expect(await content.evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
      await page.screenshot({ path: info.outputPath("central-source-policy-minimum.png") })
    }
  })
}
