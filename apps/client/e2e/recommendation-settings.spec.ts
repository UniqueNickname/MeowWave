import { expect, test } from '@playwright/test'

test.use({ timezoneId: 'Asia/Omsk' })

for (const variant of [
  { theme: 'dark', locale: 'en', width: 1360, role: 'admin', heading: 'Recommendations', offline: 'The server is offline.', save: 'Save settings', saved: 'Settings saved', reset: 'Reset to defaults', cancel: 'Cancel' },
  { theme: 'light', locale: 'ru', width: 750, role: 'admin', heading: 'Рекомендации', offline: 'Сервер недоступен.', save: 'Сохранить настройки', saved: 'Настройки сохранены', reset: 'Сбросить к исходным', cancel: 'Отмена' },
  { theme: 'dark', locale: 'en', width: 1360, role: 'user', heading: 'Settings', offline: '', save: '', saved: '', reset: '', cancel: '' },
]) {
  test(`recommendation settings: ${variant.role} ${variant.locale} ${variant.theme}`, async ({ page }, info) => {
    test.setTimeout(30_000)
    await page.addInitScript(({ theme, locale, role }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      const generation = { daily_size: 50, daily_familiar_pct: 60, thematic_size: 40, thematic_count: 6, thematic_familiar_pct: 10, weekly_home_size: 10, acoustic_size: 40, acoustic_count: 5, acoustic_familiar_pct: 30, discovery_size: 40, forgotten_size: 40, radio_size: 50, radio_familiar_pct: 20 }
      const make = () => ({
        rules: ['prepare', 'daily_mix', 'weekly_releases', 'thematic', 'acoustic', 'discovery', 'forgotten', 'radio_recording', 'radio_artist'].map((kind, i) => ({
          kind, timezone: locale === 'ru' && i === 0 ? 'Asia/Tokyo' : null, enabled: true,
          local_time: ['04:50', null, '05:05', '05:10', '05:15', '05:20', '05:25', '05:30', '05:30'][i],
          interval_days: [1, 1, 1, 3, 3, 3, 7, 3, 3][i],
        })),
        dispatch: { max_concurrent: 1, pause_ms: 0 }, freshness: { recording: 3, artist: 3 }, generation: null,
      })
      let config = make()
      let reads = 0
      let jobStatus: 'queued' | 'retry' | 'cancelled' | 'succeeded' | undefined
      Reflect.set(window, 'setRecJobRetry', () => { jobStatus = 'retry' })
      Reflect.set(window, 'setRecJobSucceeded', () => { jobStatus = 'succeeded' })
      const publishedId = '00000000-0000-4000-8000-000000000055'
      const historicalId = '00000000-0000-4000-8000-000000000056'
      const publishedMix = (job: boolean) => ({
        id: job ? publishedId : historicalId, kind: 'daily_mix',
        slot: job ? '2026-12-18' : '2026-12-17', state: 'ready',
        published_at: job ? '2026-12-18T20:48:00Z' : '2026-12-17T06:00:00Z',
      })
      const defaultRanking = { daily: { novelty_percent: 100, preference_percent: 100 }, thematic: { novelty_percent: 100, preference_percent: 100 }, daily_tag_match_percent: 8 }
      let ranking = structuredClone(defaultRanking)
      let rankingVersion = 0
      let historyReads = 0
      Reflect.set(window, 'getRankingVersion', () => rankingVersion)
      let jobRequests = 0
      Reflect.set(window, 'getRecJobRequests', () => jobRequests)
      let version = 1
      const account = { id: 'fixture-user', username: 'Listener', role, status: 'active', version: 1 }
      Reflect.set(window, 'getRecAdminReads', () => reads)
      Reflect.set(window, 'getRecAdminZones', () => config.rules.map(rule => rule.timezone))
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return account
          if (name === 'recommendation_admin_read') {
            if (++reads === 1) throw new Error('SERVER_UNREACHABLE')
            return {
              version, config: structuredClone(config), effective_generation: config.generation ?? generation,
              server_timezone: 'Asia/Omsk', server_time: '05:00',
              timing: { daily_mix: { next_due: '2026-12-19T23:00:00Z', last_success: '2026-12-18T23:00:00Z' } },
            }
          }
          if (name === 'recommendation_admin_jobs') {
            const action = args?.action as { operation: string; change?: { target: string; confirm_bulk?: boolean } }
            if (action.operation === 'history') {
              if (++historyReads === 1) throw new Error('SERVER_UNREACHABLE')
              return {
                items: [{ kind: 'daily_mix', revision: 3, attempt: 1, outcome: 'succeeded',
                  scheduled_ms: 1797633600000, queued_ms: 1797633600020, start_ms: 1797633600320,
                  finish_ms: 1797633601570, queue_wait_ms: 300, wall_ms: 1250 }],
                next_cursor: null, has_more: false, revisions: [{
                  kind: 'daily_mix', revision: 3, published_ms: 1797633601570,
                  counts: { retrieved: 150, eligible: 90, selected: 40 },
                  embedding_coverage: { denominator: 150, compatible: 34 },
                }],
              }
            }
            if (action.operation === 'tuning') {
              const request = action as unknown as { preview: boolean; change?: { config?: typeof defaultRanking; reset?: boolean; version: number }; request_id?: string }
              if (request.change && request.change.version !== rankingVersion) throw new Error('SYNC_CONFLICT')
              const next = request.change?.reset ? defaultRanking : request.change?.config ?? ranking
              if (request.request_id) {
                ranking = structuredClone(next)
                return { version: ++rankingVersion }
              }
              return { version: rankingVersion, config: structuredClone(next), defaults: defaultRanking }
            }
            if (action.operation === 'enqueue' && action.change?.target === 'all_periodic' && action.change.confirm_bulk) {
              jobRequests++
              jobStatus = 'queued'
            }
            if (action.operation === 'cancel') jobStatus = 'cancelled'
            return { items: jobStatus ? [{ id: '00000000-0000-4000-8000-000000000042', kind: 'daily_mix',
              slot: '2026-12-19', revision: 2, status: jobStatus, enqueued_at: '2026-12-19T00:10:00Z',
              ...(jobStatus === 'succeeded' ? { collection_id: publishedId } : {}),
              ...(jobStatus === 'retry' ? { error_code: 'SNAPSHOT_DB_BUSY', last_started_at: '2026-12-19T00:10:05Z',
                finished_at: '2026-12-19T00:10:07Z', next_attempt_at: '2026-12-19T00:11:07Z' } : {}) }] : [] }
          }
          if (name === 'recommendation_admin_save') {
            const change = args?.change as { action: string; version: number; config: ReturnType<typeof make> }
            if (change.version !== version) throw new Error('SYNC_CONFLICT')
            config = change.action === 'reset' ? make() : change.config
            return { version: ++version }
          }
          if (name === 'recommendations' || name === 'recommendation_cached') {
            const request = args?.action as { operation: string; kind?: string; collection_id?: string }
            if (request.operation === 'collections' && request.kind === 'daily_mix') return {
              items: [publishedMix(jobStatus === 'succeeded')], has_more: false,
            }
            if (request.operation === 'items' && [publishedId, historicalId].includes(request.collection_id ?? '')) return {
              items: [], has_more: false, collection: publishedMix(request.collection_id === publishedId),
            }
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
    await page.setViewportSize({ width: variant.width, height: 950 })
    await page.goto('/')
    await page.locator('#open-settings').click()
    if (variant.role !== 'admin') {
      await expect(page.locator('#open-recommendation-settings')).toHaveCount(0)
      await page.evaluate(() => { location.hash = '/settings/recommendations' })
      await expect(page).toHaveURL(/#\/settings$/)
      expect(await page.evaluate(() => Reflect.get(window, 'getRecAdminReads')())).toBe(0)
      return
    }
    await page.locator('#open-recommendation-settings').click()
    await expect(page).toHaveURL(/#\/settings\/recommendations$/)
    await expect(page.getByRole('heading', { name: variant.heading, exact: true })).toBeVisible()
    await expect(page.getByRole('alert')).toContainText(variant.offline)
    const panel = page.getByRole('region', { name: variant.heading, exact: true })
    await panel.getByRole('button').click()
    await expect(panel.getByText(/Asia\/Omsk/)).toBeVisible()
    const zone = panel.locator('#rec-zone')
    await expect(panel.locator('input[id^="rec-zone"]')).toHaveCount(1)
    await expect(zone).toHaveValue('')
    await expect(zone).toHaveAttribute('placeholder', 'Asia/Omsk')
    const field = panel.locator('#rec-days-daily_mix')
    const dailyCard = panel.getByRole('region', { name: variant.locale === 'ru' ? 'Микс дня' : 'Daily Mix', exact: true })
    const weeklyCard = panel.getByRole('region', { name: variant.locale === 'ru' ? 'Новинки недели' : 'Weekly Releases', exact: true })
    const weeklySelector = panel.locator('[data-schedule-select="weekly_releases"]')
    if (await weeklySelector.isVisible()) {
      await expect(dailyCard).toBeVisible()
      await expect(weeklyCard).not.toBeVisible()
      await weeklySelector.click()
      await expect(weeklyCard).toBeVisible()
      await expect(dailyCard).not.toBeVisible()
      await panel.locator('[data-schedule-select="daily_mix"]').click()
      await expect(dailyCard).toBeVisible()
    } else {
      const dailyBounds = await dailyCard.boundingBox()
      const weeklyBounds = await weeklyCard.boundingBox()
      expect(dailyBounds).not.toBeNull()
      expect(weeklyBounds).not.toBeNull()
      expect(weeklyBounds!.x).toBeCloseTo(dailyBounds!.x, 0)
      expect(weeklyBounds!.y).toBeGreaterThanOrEqual(dailyBounds!.y + dailyBounds!.height)
    }
    await expect(panel.locator('#rec-time-prepare')).not.toBeVisible()
    const count = dailyCard.locator('#rec-policy-daily_size')
    const familiar = dailyCard.locator('#rec-policy-daily_familiar_pct')
    await expect(count).toHaveValue('50')
    await expect(familiar).toHaveValue('60')
    await expect(count).toBeDisabled()
    await expect(panel.locator('#rec-policy-radio_size')).toHaveCount(1)
    await expect(field).toHaveValue('1')
    await expect(panel.getByRole('button', { name: variant.save })).toBeDisabled()
    await field.fill('91')
    await expect(panel.getByRole('button', { name: variant.save })).toBeDisabled()
    await field.fill('2')
    await panel.locator('#rec-custom').click()
    await expect(count).toBeEnabled()
    await count.fill('42')
    await familiar.fill('35')
    await panel.getByRole('button', { name: variant.save }).click()
    await expect(panel.getByRole('status')).toHaveText(variant.saved)
    const zones = () => page.evaluate(() => Reflect.get(window, 'getRecAdminZones')())
    await expect(count).toHaveValue('42')
    await expect(familiar).toHaveValue('35')
    expect((await zones())[0]).toBe(variant.locale === 'ru' ? 'Asia/Tokyo' : null)
    await zone.fill('Europe/Paris')
    await panel.getByRole('button', { name: variant.save }).click()
    await expect(panel.getByRole('status')).toHaveText(variant.saved)
    expect(await zones()).toEqual(Array.from({ length: 9 }).fill('Europe/Paris'))
    await zone.fill('')
    await panel.getByRole('button', { name: variant.save }).click()
    await expect(panel.getByRole('status')).toHaveText(variant.saved)
    expect(await zones()).toEqual(Array.from({ length: 9 }).fill(null))
    await panel.getByRole('button', { name: variant.reset }).click()
    const dialog = page.getByRole('dialog', { name: variant.reset })
    await expect(dialog).toBeVisible()
    await dialog.getByRole('button', { name: variant.cancel }).click()
    await expect(field).toHaveValue('2')
    await expect(panel.getByText(/Embeat|Catalog and embeddings|Каталог и эмбеддинги/)).toHaveCount(0)
    const ru = variant.locale === 'ru'
    const diagnostics = panel.locator('summary').filter({ hasText: ru ? 'Диагностика и ранжирование' : 'Diagnostics and ranking' })
    await diagnostics.click()
    const loadHistory = panel.getByRole('button', { name: ru ? 'Загрузить историю' : 'Load history' })
    await loadHistory.click()
    await expect(panel.getByRole('alert')).toContainText(ru ? 'Попробуйте ещё раз.' : 'Try again.')
    await loadHistory.click()
    await expect(panel.getByRole('heading', { name: ru ? 'Недавние ревизии подборок' : 'Recent collection revisions' })).toBeVisible()
    await panel.locator('summary').filter({ hasText: ru ? 'Время запуска' : 'Timings' }).click()
    await expect(panel.getByText(ru ? '1,25 с' : '1.25 s', { exact: true })).toBeVisible()
    await panel.locator('summary').filter({ hasText: ru ? 'Настройка ранжирования' : 'Ranking controls' }).click()
    await panel.getByRole('button', { name: ru ? 'Открыть настройки весов' : 'Load ranking controls' }).click()
    const novelty = panel.getByRole('spinbutton', { name: ru ? 'Вес новизны, %' : 'Novelty weight, %' }).first()
    const validate = panel.getByRole('button', { name: ru ? 'Проверить настройки' : 'Check settings' })
    const saveRanking = panel.getByRole('button', { name: ru ? 'Сохранить проверенные настройки' : 'Save checked settings' })
    await novelty.fill('126')
    await expect(validate).toBeDisabled()
    await novelty.fill('116')
    await validate.click()
    expect(await page.evaluate(() => Reflect.get(window, 'getRankingVersion')())).toBe(0)
    await expect(saveRanking).toBeEnabled()
    await saveRanking.click()
    await expect(panel.getByText(ru ? 'Сохранено для будущих генераций.' : 'Saved for future generations.')).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, 'getRankingVersion')())).toBe(1)
    await page.screenshot({ path: info.outputPath(`recommendation-diagnostics-${variant.locale}.png`) })
    await diagnostics.click()
    const manual = panel.getByRole('region', { name: ru ? 'Ручная пересборка' : 'Manual generation' })
    const queue = ru ? 'Запустить пересборку' : 'Queue rebuild'
    if (variant.width >= 1000) {
      await page.locator('#recommendation-header-action').getByRole('button').click()
      const picker = page.getByRole('dialog', { name: ru ? 'Ручная пересборка' : 'Manual generation', exact: true })
      await expect(picker).toBeVisible()
      await picker.getByRole('radio', { name: ru ? 'Все периодические подборки' : 'All scheduled collections' }).check()
      await page.screenshot({ path: info.outputPath(`manual-picker-${variant.locale}.png`) })
      await picker.getByRole('button', { name: queue }).click()
    } else {
      const target = manual.getByRole('combobox')
      const heading = await manual.getByRole('heading', { level: 2 }).boundingBox()
      const short = await target.boundingBox()
      expect(short?.x).toBe(heading?.x)
      const help = await manual.getByText(ru ? /Пересоберите рекомендации/ : /Rebuild recommendations/).boundingBox()
      expect(help?.x).toBe(heading?.x)
      const previousEnd = await panel.locator('form').evaluate(form => form.getBoundingClientRect().bottom)
      expect(heading!.y - previousEnd).toBeGreaterThanOrEqual(24)
      await target.click()
      await page.getByRole('option', { name: ru ? 'Все периодические подборки' : 'All scheduled collections' }).click()
      const long = await target.boundingBox()
      expect(long?.width).toBe(short?.width)
      expect(long?.height).toBe(short?.height)
      expect(await target.locator('span').evaluate(text => text.scrollWidth)).toBeLessThanOrEqual(
        await target.locator('span').evaluate(text => text.clientWidth),
      )
      await manual.getByRole('button', { name: queue }).click()
    }
    const confirmation = page.getByRole('dialog', { name: ru ? 'Подтвердите массовую пересборку' : 'Confirm bulk rebuild' })
    expect(await page.evaluate(() => Reflect.get(window, 'getRecJobRequests')())).toBe(0)
    await confirmation.getByRole('button', { name: queue }).click()
    await expect(confirmation).toBeHidden()
    await expect(manual.getByText(ru ? /В очереди/ : /Queued/).first()).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, 'getRecJobRequests')())).toBe(1)
    await page.evaluate(() => Reflect.get(window, 'setRecJobRetry')())
    await expect(manual.getByText(ru ? 'Во время пересборки обновлялась медиатека.' : 'The library was being updated during generation.')).toBeVisible({ timeout: 10_000 })
    const times = manual.getByText(ru ? /^В очереди:/ : /^Queued:/).locator('..').locator('span')
    await expect(times).toHaveCount(4)
    expect(await times.first().locator('..').evaluate(row => Number.parseFloat(getComputedStyle(row).columnGap))).toBeGreaterThan(0)
    await manual.screenshot({ path: info.outputPath(`manual-generation-${variant.locale}.png`) })
    await manual.getByRole('button', { name: ru ? 'Отменить задачу' : 'Cancel job' }).click()
    await expect(manual.getByText(ru ? /Отменена/ : /Cancelled/)).toBeVisible()
    await dailyCard.screenshot({ path: info.outputPath(`recommendation-card-${variant.locale}.png`) })
    await zone.scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath(`recommendation-settings-${variant.locale}.png`) })
    await page.evaluate(() => Reflect.get(window, 'setRecJobSucceeded')())
    const open = manual.getByRole('button', { name: ru ? 'Открыть подборку' : 'Open collection' })
    await expect(open).toBeVisible({ timeout: 10_000 })
    await open.click()
    await expect(page).toHaveURL(/\/recommendations\/daily_mix\/00000000-0000-4000-8000-000000000055$/)
    await expect(page.getByRole('heading', { name: ru ? /Микс дня.*суббота/i : /Daily Mix.*Saturday/i })).toBeVisible()
    await page.evaluate(() => { location.hash = '/recommendations/daily_mix/00000000-0000-4000-8000-000000000056' })
    await expect(page.getByRole('heading', { name: ru ? /Микс дня.*четверг/i : /Daily Mix.*Thursday/i })).toBeVisible()
    await page.evaluate(() => { location.hash = '/recommendations/daily' })
    await expect(page).toHaveURL(/\/recommendations\/daily_mix\/00000000-0000-4000-8000-000000000055$/)

  })
}
