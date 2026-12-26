import { expect, test } from '@playwright/test'

test('desktop Storage overview opens real node details and the full queue', async ({ page }, info) => {
  await page.setViewportSize({ width: 1866, height: 900 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.theme', 'dark')
    localStorage.setItem('meowwave.locale', 'ru')
    const account = { id: 'fixture', username: 'Listener', role: 'admin', status: 'active', desktop_authorized: true, version: 1 }
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(command: string) {
        if (command === 'native_runtime') return { platform: 'windows', version: '0.1.0' }
        if (command === 'auth_connect' || command === 'auth_profile') return account
        if (command === 'storage_admin_overview') return {
          policy: { auto_fill_enabled: true, disk_budget_bytes: 80000000000, max_concurrent_jobs: 3, revision: 1 },
          nodes: { items: [
            {
              id: 'fixture-worker', endpoint: 'https://worker.example', display_name: 'Worker One', role: 'external',
              enabled: true, online: true, disk_total_bytes: null, disk_free_bytes: null, preferred: true,
              max_concurrent_jobs: 2, active_jobs: 1, free_slots: 1, last_heartbeat: Date.now(),
              active_job_details: [{ id: 'job', kind: 'audio', title: 'Moonlit Signal' }], last_error_code: null,
              capabilities: { platform: 'linux', architecture: 'aarch64', version: '0.1.0', ffmpeg: true, ffprobe: true, ytdlp: true, flacora: false, sources: ['youtube'] },
            },
            {
              id: 'fixture-storage', endpoint: 'https://storage.example', display_name: 'Storage One', role: 'builtin',
              enabled: true, online: true, disk_total_bytes: 100000000000, disk_free_bytes: 65000000000,
              preferred: false, max_concurrent_jobs: null, active_jobs: 0, free_slots: 2,
              active_job_details: [], last_heartbeat: Date.now(), last_error_code: null, capabilities: null,
            },
          ] },
          queue: {
            counts: { queued: 1, running: 1, retry: 0, failed: 0, completed: 3, cancelled: 0 },
            items: [{ id: 'job', title: 'Moonlit Signal', kind: 'audio', status: 'queued', error_code: null, attempt: 0 }],
            batches: [],
            inventory: [{ node_id: 'fixture-storage', ready: 256, ready_bytes: 26000000000, pending: 0, missing: 0, corrupt: 0 }],
          },
        }
        if (command === 'catalog_page' || command === 'playlist_page') return { items: [], next_cursor: null }
        if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (command === 'download_inventory_snapshot') return { revision: 'one', items: [] }
        if (['followed_artists', 'saved_albums', 'download_queue'].includes(command)) return []
        return null
      },
      transformCallback() { return 0 },
    })
  })
  await page.goto('/')
  await page.locator('#open-settings').click()
  await page.locator('#open-storage-settings').click()
  await expect(page.locator('#storage-auto-fill')).toBeVisible()
  const policy = await page.locator('#storage-budget').boundingBox()
  const nodeButton = page.getByRole('button', { name: 'Worker One' })
  const node = await nodeButton.boundingBox()
  expect(node).not.toBeNull()
  expect(policy).not.toBeNull()
  expect(policy!.x).toBeGreaterThan(node!.x + node!.width)
  await expect(nodeButton).toHaveAttribute('aria-expanded', 'false')
  await page.screenshot({ path: info.outputPath('storage-overview.png'), animations: 'disabled' })
  await nodeButton.click()
  await expect(nodeButton).toHaveAttribute('aria-expanded', 'true')
  await expect(page.getByText(/aarch64/)).toBeVisible()
  await page.screenshot({ path: info.outputPath('storage-node.png'), animations: 'disabled' })
  const queue = page.getByRole('button', { name: 'История задач' })
  await queue.click()
  await expect(page.locator('#storage-budget')).not.toBeVisible()
  await expect(page.getByText('Moonlit Signal', { exact: true })).toBeVisible()
  await page.screenshot({ path: info.outputPath('storage-queue.png'), animations: 'disabled' })
})
