import { expect, test } from '@playwright/test'

for (const variant of [
  { width: 1360, theme: 'dark', locale: 'ru', ready: 'Готово', failed: 'Ошибка — ожидает повторной попытки', noSource: 'Подходящий источник аудио не найден.', mismatch: 'Длительность файла не совпадает с метаданными записи.' },
  { width: 700, theme: 'light', locale: 'en', ready: 'Ready', failed: 'Failed — waiting to retry', noSource: 'No matching audio source was found.', mismatch: 'Audio duration does not match the recording metadata.' },
]) {
  test(`verified file retires acquisition error but preserves an independent manual failure (${variant.locale})`, async ({ page }, info) => {
    let verified = false
    await page.exposeFunction('recoveryVerified', () => verified)
    await page.addInitScript(({ locale, theme }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      const id = '00000000-0000-4000-8000-000000000001'
      const file = { recording_id: id, asset_id: 'verified-asset', title: 'Recovery fixture', artist: 'Fixture Artist', size_bytes: 4096, duration_ms: 1000 }
      const old = { recording_id: id, operation_id: 'storage:obsolete', title: file.title, phase: 'retry', error: 'EXTERNAL_SOURCE_MISSING', source_key: 'storage' }
      const manual = { ...old, operation_id: 'local-file:independent', title: 'Independent manual fixture', error: 'DOWNLOAD_IDENTITY_MISMATCH', source_key: 'local-file' }
      const original = { operation_id: 'external:original', discovery_id: 'fixture-track', title: 'Manual VK fixture', phase: 'retry', error: old.error }
      const vk = { ...original, operation_id: 'local-file:vk', source_key: 'local-file:vk', error: 'VK_TRACK_MISSING' }
      let failed = true
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(command: string, args?: Record<string, unknown>) {
          if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (command === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (command === 'download_queue') {
            if (await Reflect.get(window, 'recoveryVerified')()) failed = false
            return failed ? [old, manual, original, vk] : [manual]
          }
          if (command === 'download_status') return failed ? { recording_id: id, phase: 'failed', bytes: 0, error: old.error } : null
          if (command === 'download_inventory_snapshot') {
            const present = await Reflect.get(window, 'recoveryVerified')()
            const revision = present ? 'verified' : 'registry-only'
            if (args?.reconcile) return { revision, unavailable_ids: present ? [] : [id] }
            if (args?.recordingIds) return { revision, items: present ? [file] : [] }
            return args?.knownRevision === revision ? { revision } : { revision, items: [file], ...(args?.preview ? { preview_total: 1 } : {}) }
          }
          if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (command === 'followed_artists') return []
          if (command === 'playlist_page' || command === 'catalog_page') return { items: [], next_cursor: null }
          if (command === 'recommendation_cached' || command === 'recommendations') return { items: [], has_more: false }
          if (command === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          return null
        },
      })
    }, variant)
    await page.setViewportSize({ width: variant.width, height: 900 })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    await page.locator('#open-downloads').click()
    const saved = page.locator('#download-saved-list li')
    const queue = page.locator('#download-queue-list')
    await expect(saved).toHaveCount(1)
    await expect(saved.getByText(variant.ready, { exact: true })).toHaveCount(0)
    await expect(queue.getByText(variant.mismatch, { exact: true })).toBeVisible()
    await expect(queue.getByText(variant.noSource, { exact: true })).toBeVisible()
    await expect(queue.getByText('Manual VK fixture', { exact: true })).toHaveCount(1)
    await expect(queue.getByText(/Crawlora/)).toBeVisible()
    await page.screenshot({ path: info.outputPath('before-reconcile.png') })

    verified = true
    await expect(saved.getByText(variant.ready, { exact: true })).toBeVisible({ timeout: 8000 })
    await expect(queue.locator('li')).toHaveCount(1)
    await expect(queue.getByText(variant.mismatch, { exact: true })).toBeVisible()
    await expect(queue.getByText(variant.failed, { exact: true })).toHaveCount(1)
    await expect(queue.getByText(variant.noSource, { exact: true })).toHaveCount(0)
    await page.screenshot({ path: info.outputPath('after-reconcile.png') })
  })
}
