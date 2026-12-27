import { expect, test } from '@playwright/test'

for (const { locale, width } of [{ locale: 'ru', width: 1866 }, { locale: 'en', width: 530 }]) {
  test(`artwork queue reflects native statuses and refreshes (${locale})`, async ({ page }, info) => {
    test.setTimeout(30_000)
    const ru = locale === 'ru'
    await page.setViewportSize({ width, height: 900 })
    await page.addInitScript(({ locale }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', 'dark')
      const profile = { id: 'fixture', username: 'Listener', status: 'active', role: 'admin', version: 1 }
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, 'artworkPhase', 'processing')
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(command: string) {
          if (command === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (command === 'auth_profile' || command === 'auth_connect') return profile
          if (command === 'ambient_background_queue_preview') return 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGMwmHAfAAKTAaDXCp6dAAAAAElFTkSuQmCC'
          if (command === 'ambient_background_queue') {
            const phase = Reflect.get(window, 'artworkPhase')
            if (phase === 'error') return { server: null, local_total: 1, local_items: [{ recording_id: 'recording', title: 'Fresh download', album: 'Local album', artist: 'Local artist' }] }
            if (phase === 'empty') return { server: { total: 0, active: 0, ready: 0, items: [] }, local_total: 0, local_items: [] }
            return { server: { total: 2, active: phase === 'processing' ? 1 : 0, ready: phase === 'ready' ? 2 : 0, items: [
              { source_digest: '1'.repeat(64), phase, requested_at: 1700000000000, labels: [{ kind: 'release', entity_id: 'album', title: 'Fixture Album', artist: 'Fixture Artist' }, { kind: 'recording', entity_id: 'one', title: 'Fixture track one', album: 'Fixture Album' }, { kind: 'recording', entity_id: 'two', title: 'Fixture track two', album: 'Fixture Album' }], label_count: 3, preview: 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGMwmHAfAAKTAaDXCp6dAAAAAElFTkSuQmCC' },
              { source_digest: '2'.repeat(64), phase: phase === 'ready' ? 'ready' : 'queued', requested_at: 1700000000000 },
            ] }, local_total: 0, local_items: [] }
          }
          if (command === 'followed_artists' || command === 'download_queue' || command === 'saved_albums') return []
          if (command === 'catalog_page' || command === 'playlist_page') return { items: [], next_cursor: null }
          if (command === 'download_inventory_snapshot') return { revision: 'one', items: [] }
          if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
          return null
        },
        transformCallback() { return 0 },
      })
    }, { locale })
    await page.goto('/')
    if (await page.locator('#auth-username').isVisible()) {
      await page.locator('#auth-username').fill('Listener')
      await page.locator('#auth-password').fill('fixture')
      await page.locator('#auth-password').press('Enter')
    }
    await page.locator('#open-downloads').click()
    await page.locator('#downloads-tab-artwork').click()
    const section = page.getByRole('region', { name: ru ? 'Обложки' : 'Artwork', exact: true })
    const refresh = section.getByRole('button', { name: ru ? 'Обновить список' : 'Refresh downloads' })
    const rows = section.locator('li')
    await expect(rows).toHaveCount(2)
    await expect(rows.first()).toContainText(ru ? 'Обрабатывается' : 'Processing')
    await expect(rows.last()).toContainText(ru ? 'В очереди на апскейл' : 'Queued for upscaling')
    await expect(rows.first()).toContainText('Fixture Album')
    await expect(rows.first()).toContainText('Fixture track one')
    await expect(rows.first()).toContainText('Fixture track two')
    await expect(rows.first().locator('img')).toBeVisible()
    await expect(rows.last()).toContainText(ru ? 'Обложка не определена' : 'Unknown artwork')
    await expect(rows.last()).toContainText('22222222…22222222')
    await page.screenshot({ path: info.outputPath('artwork-queue.png'), animations: 'disabled' })
    await page.evaluate(() => Reflect.set(window, 'artworkPhase', 'ready'))
    await expect(rows.first()).toContainText(ru ? 'Готово' : 'Ready', { timeout: 8000 })
    await expect(rows.last().locator('img')).toBeVisible()
    await expect(rows.last()).toContainText(ru ? 'Обложка не определена' : 'Unknown artwork')
    await page.evaluate(() => Reflect.set(window, 'artworkPhase', 'error'))
    await refresh.click()
    await expect(section.getByRole('alert')).toBeVisible()
    await expect(rows).toHaveCount(1)
    await expect(rows.first()).toContainText('Fresh download')
    await expect(rows.first()).toContainText('Local album')
    await page.evaluate(() => Reflect.set(window, 'artworkPhase', 'empty'))
    await refresh.click()
    await expect(section.getByText(ru ? 'Запросов на улучшение обложек пока нет.' : 'No artwork requests yet.')).toBeVisible()
    await expect(section.getByRole('alert')).toHaveCount(0)
    await page.locator('#downloads-tab-audio').click()
    await expect(section).toHaveCount(0)
  })
}
