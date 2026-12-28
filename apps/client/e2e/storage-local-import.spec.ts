import { expect, test } from '@playwright/test'

for (const variant of [
  { width: 1360, locale: 'ru', theme: 'dark', history: 'История задач', label: 'Передача локального файла', external: 'Поиск источника', audio: 'Аудио', cover: 'Обложка', technical: 'Технические сведения', connect: 'Не удалось соединиться со Storage', parked: 'Ожидает источник или локальную копию' },
  { width: 700, locale: 'en', theme: 'light', history: 'Task history', label: 'Transfer local file', external: 'Resolve source', audio: 'Audio', cover: 'Artwork', technical: 'Technical details', connect: 'Could not connect to Storage', parked: 'Waiting for a source' },
]) {
  test(`storage local import is distinct from provider resolution: ${variant.locale}`, async ({ page }, info) => {
    await page.addInitScript(({ locale, theme }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', theme)
      Reflect.set(window, 'isTauri', true)
      const account = { id: 'fixture-user', username: 'Listener', role: 'admin', status: 'active', version: 1 }
      const pending = { recording_id: 'recording', release_id: null, kind: 'resolve', status: 'queued', attempt: 0, next_attempt_at: 0, error_code: null, batch_id: null }
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return account
          if (name === 'storage_admin_overview') return {
            policy: { auto_fill_enabled: true, revision: 1, disk_budget_bytes: 100000000000, max_concurrent_jobs: 2 },
            nodes: { items: [] },
            queue: { counts: { queued: 1, running: 0, retry: 1, failed: 2, completed: 1, cancelled: 1 },
              items: [{ ...pending, id: 'local', title: '9Lana — BALALAIKA Acoustic Version', local_import: true },
                { ...pending, id: 'external', title: 'Other artist — Song', status: 'failed', attempt: 6, error_code: 'SOURCE_UNAVAILABLE',
                  diagnostics: { local_state: 'client_deferred', local_reason: 'network_connect', known_sources: ['flacora', 'youtube'],
                    source_attempts: [{ provider: 'youtube', outcome: 'timeout', elapsed_ms: 80 }] } },
                { ...pending, id: 'parked', title: 'Waiting fixture', kind: 'audio', status: 'retry', error_code: 'WAITING_FOR_SOURCE' },
                { ...pending, id: 'done', title: 'Completed fixture', status: 'completed' },
                { ...pending, id: 'paused', title: 'Cancelled fixture', status: 'cancelled', error_code: 'OWNER_CANCELLED' },
                { ...pending, id: 'cover', title: 'Album cover', recording_id: null, release_id: 'release', kind: 'artwork', status: 'failed', error_code: 'SOURCE_UNAVAILABLE' }],
              batches: [], inventory: [], deletion_candidates: [] },
          }
          if (name === 'followed_artists' || name === 'download_queue') return []
          if (['playlist_page', 'catalog_page', 'recommendations', 'recommendation_cached'].includes(name)) return { items: [], next_cursor: null }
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
    await page.locator('#open-settings').click()
    await page.locator('#open-storage-settings').click()
    const history = page.getByRole('button', { name: variant.history, exact: true })
    await expect(history).toBeVisible()
    await history.click()
    await expect(page.getByText('Completed fixture', { exact: true })).toBeVisible()
    await expect(page.getByText('Cancelled fixture', { exact: true })).toBeVisible()
    const local = page.getByRole('listitem').filter({ hasText: '9Lana — BALALAIKA Acoustic Version' })
    const external = page.getByRole('listitem').filter({ hasText: 'Other artist — Song' })
    await expect(local.getByText(variant.label, { exact: false })).toBeVisible()
    await expect(local.getByText(variant.external, { exact: false })).toHaveCount(0)
    await expect(external.getByText(variant.external, { exact: false })).toBeVisible()
    await expect(external.getByText(variant.external, { exact: false })).toContainText(variant.audio)
    await expect(external.getByText(variant.connect, { exact: false })).toBeVisible()
    const cover = page.getByRole('listitem').filter({ hasText: 'Album cover' })
    await expect(cover.getByText(variant.cover, { exact: false })).toBeVisible()
    await external.getByText(variant.technical, { exact: true }).click()
    await expect(external.getByText(/Flacora/)).toBeVisible()
    await expect(external.getByText(/YouTube.*80/)).toBeVisible()
    const parked = page.getByRole('listitem').filter({ hasText: 'Waiting fixture' })
    await expect(parked.getByText(variant.parked, { exact: true })).toBeVisible()
    await parked.scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('storage-waiting-for-source.png') })
    await local.scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('storage-local-import.png') })
  })
}
