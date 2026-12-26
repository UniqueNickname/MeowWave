import type { Page } from '@playwright/test'
import { expect, test } from '@playwright/test'

async function nativeWindow(page: Page, { signedIn, decorated = false, locale = 'en' }: { signedIn: boolean; decorated?: boolean; locale?: string }) {
  await page.addInitScript(({ signedIn, decorated, locale }) => {
    localStorage.setItem('meowwave.locale', locale)
    localStorage.setItem('meowwave.theme', 'dark')
    let maximized = false
    let resizeCallback = 0
    let nextCallback = 0
    const callbacks = new Map<number, (event: unknown) => void>()
    const commands: string[] = []
    const account = { id: 'chrome-fixture', username: 'Listener', status: 'active', role: 'user', version: 1 }
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, 'chromeCommands', commands)
    Reflect.set(window, 'resizeWindow', (value: boolean) => {
      maximized = value
      callbacks.get(resizeCallback)?.({ event: 'tauri://resize', id: 1, payload: { width: 1200, height: 700 } })
    })
    Reflect.set(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', { unregisterListener() {} })
    Reflect.set(window, '__TAURI_INTERNALS__', {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
      transformCallback(callback: (event: unknown) => void) {
        callbacks.set(++nextCallback, callback)
        return nextCallback
      },
      async invoke(name: string, args?: { label?: string; event?: string; handler?: number }) {
        if (name.startsWith('plugin:window|')) {
          if (args?.label !== 'main') throw new Error('Unexpected native window')
          if (name === 'plugin:window|is_decorated') return decorated
          if (name === 'plugin:window|is_maximized') return maximized
          if (name === 'plugin:window|toggle_maximize') maximized = !maximized
          commands.push(name)
          return undefined
        }
        if (name === 'plugin:event|listen') {
          if (args?.event === 'tauri://resize') resizeCallback = args.handler ?? 0
          return 1
        }
        if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0' }
        if (name === 'auth_profile') return signedIn ? account : null
        if (name === 'followed_artists' || name === 'download_queue' || name.endsWith('_conflicts')) return []
        if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendations' || name === 'recommendation_cached') return { items: [], next_cursor: null }
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
        if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
        return null
      },
    })
  }, { signedIn, decorated, locale })
}

test('frameless workspace uses the same native window, updates the maximize label and keeps keyboard focus', async ({ page }, info) => {
  await nativeWindow(page, { signedIn: true })
  await page.setViewportSize({ width: 1360, height: 800 })
  await page.goto('/')
  const controls = page.getByRole('group', { name: 'Window controls' })
  await expect(controls).toBeVisible()
  const ids = await controls.getByRole('button').evaluateAll(buttons => buttons.map(button => button.id))
  expect(ids).toEqual(['window-close', 'window-maximize', 'window-minimize'])
  await expect(page.locator('header[data-window-drag-region]')).toBeVisible()
  expect(await controls.locator('[data-window-drag-region]').count()).toBe(0)
  const maximize = controls.getByRole('button', { name: 'Maximize window' })
  await maximize.focus()
  await maximize.press('Enter')
  const restore = controls.getByRole('button', { name: 'Restore window' })
  await expect(restore).toBeFocused()
  await restore.press('Enter')
  await expect(maximize).toBeVisible()
  await page.evaluate(() => Reflect.get(window, 'resizeWindow')(true))
  await expect(restore).toBeVisible()
  await controls.getByRole('button', { name: 'Minimize window' }).click()
  await controls.getByRole('button', { name: 'Close window' }).click()
  expect(await page.evaluate(() => Reflect.get(window, 'chromeCommands'))).toEqual([
    'plugin:window|toggle_maximize', 'plugin:window|toggle_maximize',
    'plugin:window|minimize', 'plugin:window|close',
  ])
  await page.screenshot({ path: info.outputPath('window-workspace.png'), fullPage: true })
  await page.setViewportSize({ width: 320, height: 480 })
  const topbar = page.locator('header[data-window-drag-region]')
  expect(await topbar.evaluate(element => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
  await expect(controls.getByRole('button', { name: 'Minimize window' })).toBeVisible()
  await page.screenshot({ path: info.outputPath('window-workspace-narrow.png'), fullPage: true })
})

test('window controls remain reachable on login and standalone settings at minimum window width', async ({ page }, info) => {
  await nativeWindow(page, { signedIn: false, locale: 'ru' })
  await page.setViewportSize({ width: 320, height: 480 })
  await page.goto('/')
  const controls = page.getByRole('group', { name: 'Управление окном' })
  await expect(controls).toBeVisible()
  await expect(page.locator('header[data-window-drag-region]')).toBeVisible()
  await expect(page.locator('#open-settings')).toBeVisible()
  await page.screenshot({ path: info.outputPath('window-login.png'), fullPage: true })
  await page.locator('#open-settings').click()
  await expect(controls).toBeVisible()
  await expect(page.locator('#settings-back')).toBeVisible()
  expect(await page.locator('body').evaluate(element => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
  await page.screenshot({ path: info.outputPath('window-settings.png'), fullPage: true })
})

test('system-decorated native windows and browser previews do not duplicate OS controls', async ({ page, context }) => {
  await nativeWindow(page, { signedIn: false, decorated: true })
  await page.goto('/')
  await expect(page.locator('#open-settings')).toBeVisible()
  await expect(page.locator('#window-close')).toHaveCount(0)
  const browser = await context.browser()!.newPage()
  await browser.goto(page.url())
  await expect(browser.getByRole('heading', { name: 'MeowWave' })).toBeVisible()
  await expect(browser.locator('#window-close')).toHaveCount(0)
  await browser.close()
})

test('empty workspace and access-header surfaces invoke native drag without intercepting controls', async ({ page }) => {
  await nativeWindow(page, { signedIn: true })
  await page.setViewportSize({ width: 1866, height: 900 })
  await page.goto('/')
  const header = page.locator('header[data-window-drag-region]')
  await expect(header).toBeVisible()
  const search = page.locator('#catalog-search')
  const controls = page.getByRole('group', { name: 'Window controls' })
  await expect(search).toBeVisible()
  await expect.poll(async () => {
    const box = (await controls.boundingBox())!
    return { x: Math.round(box.x), y: Math.round(box.y), width: Math.round(box.width), height: Math.round(box.height) }
  }).toEqual({ x: 24, y: 25, width: 140, height: 50 })
  const history = (await controls.boundingBox())!
  const searchBox = (await search.boundingBox())!
  const account = (await header.locator('nav').boundingBox())!
  const left = { x: (history.x + history.width + 95 + searchBox.x) / 2, y: searchBox.y + searchBox.height / 2 }
  const right = { x: (searchBox.x + searchBox.width + account.x) / 2, y: left.y }
  const commands = () => page.evaluate(() => Reflect.get(window, 'chromeCommands') as string[])
  for (const point of [left, right]) {
    expect(await page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.hasAttribute('data-window-drag-region'), point)).toBe(true)
    await page.mouse.move(point.x, point.y)
    await page.mouse.down()
    await page.mouse.move(point.x + 8, point.y + 3)
    await page.mouse.up()
  }
  await expect.poll(commands).toEqual(['plugin:window|start_dragging', 'plugin:window|start_dragging'])
  await page.mouse.click(right.x, right.y, { button: 'right' })
  await page.locator('#catalog-query').click()
  await page.locator('#catalog-query').fill('fixture')
  await expect(page.locator('#catalog-query')).toBeFocused()
  expect(await commands()).toHaveLength(2)
  await page.mouse.dblclick(right.x, right.y)
  await expect(controls.getByRole('button', { name: 'Restore window' })).toBeVisible()
  await expect.poll(commands).toEqual([
    'plugin:window|start_dragging', 'plugin:window|start_dragging',
    'plugin:window|start_dragging', 'plugin:window|toggle_maximize',
  ])
})

test('the full strip above search starts a window drag', async ({ page }, info) => {
  await nativeWindow(page, { signedIn: true, locale: 'ru' })
  await page.goto('/')
  await expect(page.locator('header[data-window-drag-region]')).toBeVisible()
  let drags = 0
  for (const width of [1866, 1000, 320]) {
    await page.setViewportSize({ width, height: 900 })
    const search = (await page.locator('#catalog-search').boundingBox())!
    await page.screenshot({ path: info.outputPath(`strip-${width}.png`), clip: { x: 0, y: 0, width, height: 150 } })
    for (const x of [1, width / 2, width - 1]) {
      for (const y of [1, Math.floor(search.y) - 1]) {
        await page.mouse.click(x, y)
        drags++
        await expect.poll(() => page.evaluate(() => (Reflect.get(window, 'chromeCommands') as string[])
          .filter(name => name === 'plugin:window|start_dragging').length)).toBe(drags)
      }
    }
  }
})

test('login and standalone settings have an active drag surface', async ({ page }) => {
  await nativeWindow(page, { signedIn: false })
  await page.setViewportSize({ width: 1000, height: 700 })
  await page.goto('/')
  const header = page.locator('header[data-window-drag-region]')
  await expect(header).toBeVisible()
  for (const access of ['login', 'settings']) {
    if (access === 'settings') await page.locator('#open-settings').click()
    const box = (await header.boundingBox())!
    const point = { x: box.x + box.width / 2, y: box.y + box.height / 2 }
    expect(await page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.hasAttribute('data-window-drag-region'), point)).toBe(true)
    await page.mouse.click(point.x, point.y)
    await expect.poll(() => page.evaluate(() => (Reflect.get(window, 'chromeCommands') as string[]).filter(name => name === 'plugin:window|start_dragging').length)).toBe(access === 'login' ? 1 : 2)
  }
})
