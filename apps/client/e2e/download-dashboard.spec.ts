import type { Page } from '@playwright/test'
import { expect, test } from '@playwright/test'

async function expectViewportShell(page: Page) {
  await expect.poll(() => page.evaluate(() => ({
    scrollY: window.scrollY,
    overflow: document.documentElement.scrollHeight - window.innerHeight,
  }))).toEqual({ scrollY: 0, overflow: 0 })
  await expect(page.locator('#local-player')).toBeInViewport({ ratio: 1 })
}

test('desktop download tabs show real queue rows and independent summaries side by side', async ({ page }, info) => {
  test.setTimeout(45_000)
  await page.setViewportSize({ width: 1866, height: 900 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'ru')
    localStorage.setItem('meowwave.theme', 'dark')
    localStorage.setItem('meowwave.library-compact', 'false')
    Reflect.set(window, 'isTauri', true)
    const account = { id: 'fixture', username: 'Listener', role: 'user', status: 'active', version: 1 }
    const items = Array.from({ length: 30 }, (_, i) => ({
      recording_id: `saved-${i}`, title: `Track ${i + 1}`, artist: 'Fixture artist', album: 'Fixture record',
      size_bytes: 4194304 * (i + 1), duration_ms: 147000 + 9000 * i, saved_at: 1700000000 + i,
      file_details: { delivery: 'direct', origin: { provider: 'youtube', method: 'provider_download', confidence: 'verified_descriptor', source_url: null }, audio: { container: 'FLAC' } },
    }))
    let parallelism = 3
    let canceled = false
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(command: string, args?: Record<string, unknown>) {
        if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
        if (command === 'auth_profile' || command === 'auth_connect') return account
        if (command === 'download_inventory_snapshot') return { revision: 'one', items, unavailable_ids: [], preview_total: items.length }
        if (command === 'download_list') return items
        if (command === 'download_cancel_all') { canceled = true; return undefined }
        if (command === 'download_queue') return canceled ? [] : [
          { recording_id: 'incoming', operation_id: 'download-1', title: 'Incoming track', artist: 'Fixture artist', phase: 'downloading', source_key: 'storage', duration_ms: 180000 },
          { recording_id: 'waiting', operation_id: 'download-2', title: 'Waiting track', artist: 'Fixture artist', phase: 'queued', source_key: 'storage', duration_ms: 120000 },
          { recording_id: 'paused', operation_id: 'storage:paused', title: 'Paused track', artist: 'Fixture artist', phase: 'retry', source_key: 'storage', error: 'DOWNLOAD_OWNER_CANCELED' },
        ]
        if (command === 'download_status') return canceled ? null : { recording_id: 'incoming', phase: 'downloading', bytes: 1048576, error: null }
        if (command === 'ambient_background_queue') return { server: { total: 4, active: 1, ready: 1, items: ['processing', 'queued', 'ready', 'waiting_original'].map((phase, i) => ({ phase, source_digest: String(i + 1).repeat(64), requested_at: 1700000000000 })) }, local_total: 0, local_items: [] }
        if (command === 'lyrics_library_status') return { total: 5, found: 2, missing: 1, pending: 2, retry: 1, timing_samples: 8, average_lookup_ms: 4000, estimated_remaining_ms: 6000, tracks: [{ recording_id: 'saved-0', phase: 'retry' }, { recording_id: 'saved-1', phase: 'queued' }, { recording_id: 'saved-2', phase: 'found' }, { recording_id: 'saved-3', phase: 'missing' }] }
        if (command === 'embedding_analysis_status') return { total: 5, complete: 2, retry: 0, model_known: true, phase: 'analyzing', recording_id: 'saved-0', parallelism, active_count: 2, analyzing_count: 2, server_limit: 5, timing_samples: 7, average_analysis_ms: 30000, estimated_remaining_ms: 60000, tracks: [{ recording_id: 'saved-0', phase: 'analyzing' }, { recording_id: 'saved-1', phase: 'analyzing' }, { recording_id: 'saved-2', phase: 'queued' }] }
        if (command === 'set_embedding_parallelism') { parallelism = Number(args?.parallelism); return undefined }
        if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (command === 'followed_artists') return [{ id: 'fixture-artist', name: 'Followed artist' }]
        if (command === 'saved_albums') return []
        if (command === 'playlist_page') return { items: Array.from({ length: 25 }, (_, i) => ({ id: `playlist-${i}`, title: `Playlist ${i + 1}`, revision: 1, item_count: 0 })), next_cursor: null }
        if (command === 'catalog_page') return { items: [], next_cursor: null }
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
  // A long library used to place its invisible headings outside the scrollport,
  // which made every page scroll underneath the player.
  await expect(page.locator('#library-artists')).toBeAttached()
  const library = page.locator('#library-content')
  await library.hover()
  await page.mouse.wheel(0, 900)
  await expect.poll(() => library.evaluate(element => element.scrollTop)).toBeGreaterThan(0)
  await expectViewportShell(page)
  await page.locator('#open-downloads').click()
  const link = page.getByRole('button', { name: 'Указать источник аудио', exact: true })
  await link.focus()
  await link.press('Enter')
  await expect(page.locator('#manual-youtube-url')).toBeVisible()
  await page.getByRole('dialog').getByRole('button', { name: 'Отмена', exact: true }).click()
  await expect(page.locator('#manual-youtube-url')).toBeHidden()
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
    await expectViewportShell(page)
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
      const main = page.locator('[data-library-layout] > main')
      const playerY = (await page.locator('#local-player').boundingBox())!.y
      // Scrolling the summary must never scroll the workspace or the list.
      await summaryHeading.locator('../..').hover()
      await page.mouse.wheel(0, 900)
      await expectViewportShell(page)
      await expect.poll(() => main.evaluate(element => element.scrollTop)).toBe(0)
      const last = panel.locator('#download-saved-list li').last()
      await last.scrollIntoViewIfNeeded()
      await expect(last).toBeInViewport()
      await expect(summaryHeading).toBeInViewport()
      await expectViewportShell(page)
      await expect.poll(() => main.evaluate(element => element.scrollTop)).toBe(0)
      expect((await page.locator('#local-player').boundingBox())!.y).toBe(playerY)
      await page.screenshot({ path: info.outputPath('downloads-audio-scrolled.png'), animations: 'disabled' })
    }
  }
  const increase = page.locator('#downloads-panel').getByRole('button', { name: 'Увеличить число параллельных задач' })
  await expect(increase).toBeInViewport()
  await increase.click()
  await expect(page.locator('#embedding-parallelism')).toContainText('4')

  // On a narrower desktop the dashboard stacks and main becomes the scroller.
  await page.setViewportSize({ width: 1100, height: 720 })
  await page.locator('#downloads-tab-audio').click()
  const main = page.locator('[data-library-layout] > main')
  const last = page.locator('#download-saved-list li').last()
  await last.scrollIntoViewIfNeeded()
  await expect(last).toBeInViewport()
  await expect.poll(() => main.evaluate(element => element.scrollTop)).toBeGreaterThan(0)
  await expectViewportShell(page)
  await page.screenshot({ path: info.outputPath('downloads-narrow-desktop.png'), animations: 'disabled' })
  await page.locator('#cancel-all-downloads').click()
  await expect(page.locator('#cancel-all-downloads')).toHaveCount(0)
  await expect(page.locator('#download-queue-list')).toHaveCount(0)
  await expect(page.locator('#download-saved-list li').first()).toBeVisible()
  await page.screenshot({ path: info.outputPath('downloads-canceled.png'), animations: 'disabled' })
})
