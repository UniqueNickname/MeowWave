import { expect, test } from '@playwright/test'

test('desktop download tabs show real queue rows and independent summaries side by side', async ({ page }, info) => {
  test.setTimeout(45_000)
  await page.setViewportSize({ width: 1866, height: 900 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'ru')
    localStorage.setItem('meowwave.theme', 'dark')
    localStorage.setItem('meowwave.library-compact', 'false')
    Reflect.set(window, 'isTauri', true)
    const account = { id: 'fixture', username: 'Listener', role: 'user', status: 'active', version: 1 }
    const items = Array.from({ length: 5 }, (_, i) => ({
      recording_id: `saved-${i}`, title: `Track ${i + 1}`, artist: 'Fixture artist', album: 'Fixture record',
      size_bytes: 4194304 * (i + 1), duration_ms: 147000 + 9000 * i, saved_at: 1700000000 + i,
      file_details: { delivery: 'direct', origin: { provider: 'youtube', method: 'provider_download', confidence: 'verified_descriptor', source_url: null }, audio: { container: 'FLAC' } },
    }))
    let parallelism = 3
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(command: string, args?: Record<string, unknown>) {
        if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
        if (command === 'auth_profile' || command === 'auth_connect') return account
        if (command === 'download_inventory_snapshot') return { revision: 'one', items, unavailable_ids: [], preview_total: items.length }
        if (command === 'download_list') return items
        if (command === 'download_queue') return [
          { recording_id: 'incoming', operation_id: 'download-1', title: 'Incoming track', artist: 'Fixture artist', phase: 'downloading', source_key: 'storage', duration_ms: 180000 },
          { recording_id: 'waiting', operation_id: 'download-2', title: 'Waiting track', artist: 'Fixture artist', phase: 'queued', source_key: 'storage', duration_ms: 120000 },
        ]
        if (command === 'download_status') return { recording_id: 'incoming', phase: 'downloading', bytes: 1048576, error: null }
        if (command === 'ambient_background_queue') return { server: { total: 4, active: 1, ready: 1, items: ['processing', 'queued', 'ready', 'waiting_original'].map((phase, i) => ({ phase, source_digest: String(i + 1).repeat(64), requested_at: 1700000000000 })) }, local_total: 0, local_items: [] }
        if (command === 'lyrics_library_status') return { total: 5, found: 2, missing: 1, pending: 2, retry: 1, timing_samples: 8, average_lookup_ms: 4000, estimated_remaining_ms: 6000, tracks: [{ recording_id: 'saved-0', phase: 'retry' }, { recording_id: 'saved-1', phase: 'queued' }, { recording_id: 'saved-2', phase: 'found' }, { recording_id: 'saved-3', phase: 'missing' }] }
        if (command === 'embedding_analysis_status') return { total: 5, complete: 2, retry: 0, model_known: true, phase: 'analyzing', recording_id: 'saved-0', parallelism, active_count: 2, analyzing_count: 2, server_limit: 5, timing_samples: 7, average_analysis_ms: 30000, estimated_remaining_ms: 60000, tracks: [{ recording_id: 'saved-0', phase: 'analyzing' }, { recording_id: 'saved-1', phase: 'analyzing' }, { recording_id: 'saved-2', phase: 'queued' }] }
        if (command === 'set_embedding_parallelism') { parallelism = Number(args?.parallelism); return undefined }
        if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (command === 'followed_artists' || command === 'saved_albums') return []
        if (command === 'playlist_page' || command === 'catalog_page') return { items: [], next_cursor: null }
        if (command === 'recommendation_cached' || command === 'recommendations') return { items: [], has_more: false }
        if (command === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
        return null
      },
      transformCallback() { return 0 },
    })
  })
  await page.goto('/')
  if (await page.locator('#auth-username').isVisible()) {
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('fixture')
    await page.locator('#auth-password').press('Enter')
  }
  await page.locator('#open-downloads').click()
  for (const [tab, row, summary] of [
    ['audio', 'Incoming track', 'На этом устройстве'],
    ['artwork', '11111111…11111111', 'Хранилище'],
    ['lyrics', 'Track 1', 'Тексты в медиатеке'],
    ['embeddings', 'Track 1', 'Анализ на устройстве'],
  ]) {
    await page.locator(`#downloads-tab-${tab}`).click()
    const panel = page.locator('#downloads-panel')
    await expect(panel.locator('li').filter({ hasText: row }).first()).toBeVisible()
    const summaryHeading = panel.getByRole('heading', { name: summary, exact: true })
    await expect(summaryHeading).toBeVisible()
    const header = panel.locator('h2').first()
    const [mainBox, sideBox] = await Promise.all([header.boundingBox(), summaryHeading.boundingBox()])
    expect(mainBox).not.toBeNull()
    expect(sideBox).not.toBeNull()
    expect(Math.abs(mainBox!.y - sideBox!.y)).toBeLessThan(2)
    expect(sideBox!.x).toBeGreaterThan(mainBox!.x + 700)
    await page.screenshot({ path: info.outputPath(`downloads-${tab}.png`), animations: 'disabled' })
    if (tab === 'lyrics') {
      await expect(panel.getByText('Текст сохранён', { exact: true })).toBeVisible()
      await expect(panel.getByText('Текст не найден', { exact: true })).toBeVisible()
    }
    if (tab === 'audio') {
      const last = panel.locator('#download-saved-list li').last()
      await last.scrollIntoViewIfNeeded()
      await expect(last).toBeInViewport()
      await expect(summaryHeading).toBeInViewport()
    }
  }
  const increase = page.locator('#downloads-panel').getByRole('button', { name: 'Увеличить число параллельных задач' })
  await expect(increase).toBeInViewport()
  await increase.click()
  await expect(page.locator('#embedding-parallelism')).toContainText('4')
})
