import { expect, test } from '@playwright/test'

for (const scenario of [{ locale: 'ru', width: 1360, debug: true }, { locale: 'en', width: 480, debug: true }, { locale: 'en', width: 1360, debug: false }]) {
  test(`JSON import diagnostics survive reload and show unresolved tracks (${scenario.locale}, debug=${scenario.debug})`, async ({ page }, info) => {
    const ru = scenario.locale === 'ru'
    await page.setViewportSize({ width: scenario.width, height: 900 })
    await page.addInitScript(({ locale, debug }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', 'dark')
      const items = ['Found song', 'Missing song', 'Unavailable song'].map((title, i) => ({ line_id: String(i + 1), title, artists: ['Fixture artist'] }))
      const id = '3f7c9e71-e7ac-4493-ae55-00d1a083219b'
      const base = {
        id, source: 'json', items, title: 'Completed JSON', initialTitle: 'Completed JSON', alsoLike: true,
        autoYandex: true, phase: 'completed', playlistId: 'playlist', report: { preview: { id: 'preview', items: items.map(item => ({ line_id: item.line_id, payload: item, state: 'unmatched' })) } },
        result: { preview_id: 'preview', playlist: { id: 'playlist' }, imported: [{ line_id: '1', recording_id: 'recording' }], skipped: ['2', '3'], unresolved: [] },
        rows: {}, selected: {}, yandexDone: { '1': 'imported', '2': 'missing', '3': 'unavailable' },
        diagnostics: { job: [], lines: { '2': [{ at: '2026-12-23T03:00:00Z', stage: 'lookup', provider: 'monochrome', code: 'PROVIDER_NO_MATCH', count: 0 }] } },
      }
      const failing = {
        ...base, id: '13aa9f9e-1f92-46af-a492-2742a804cc83', title: 'Interrupted JSON', phase: 'error', error: true,
        diagnostics: undefined, yandexDone: { '1': 'imported', '2': 'imported' }, rows: { '2': { recordingId: 'second', choices: [], partial: false } },
        yandexRetryRequest: { preview_id: 'preview', operation_id: 'pending', playlist_id: 'playlist', title: 'Interrupted JSON',
          resolutions: [{ line_id: '2', recording_id: 'second' }], skip: [], also_like: true, retry_yandex: true },
      }
      const logDirectory = 'C:\\MeowWave\\profiles\\fixture\\import-logs\\device'
      let jobs = JSON.parse(localStorage.getItem('fixture-import-jobs') ?? 'null') ?? [base, failing]
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return { status: 'active', username: 'Listener', id: 'demo', role: 'user', version: 1 }
          if (name === 'import_jobs') {
            if (args?.jobs) { jobs = args.jobs; localStorage.setItem('fixture-import-jobs', JSON.stringify(jobs)) }
            return { scope: 'fixture', jobs, ...(debug ? { log_directory: logDirectory, log_failed: false } : {}) }
          }
          // eslint-disable-next-line prefer-promise-reject-errors -- Tauri rejects with the serialized error code.
          if (name === 'import_confirm') return Promise.reject('IDEMPOTENCY_MISMATCH')
          if (name === 'yandex_music') return { login: null }
          if (name === 'download_inventory_snapshot') return { revision: 'first', items: [] }
          if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendations') return { items: [], next_cursor: null }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums' || name === 'download_list') return []
          return null
        },
        transformCallback() { return 0 },
      })
    }, scenario)
    await page.goto('/#/settings/transfer')
    const jobArticle = (name: string) => page.locator('article').filter({ hasText: name })
    const open = ru ? 'Открыть задачу' : 'Open job'
    await jobArticle('Completed JSON').getByRole('button', { name: open }).click()
    const diagnostics = page.getByRole('region', { name: ru ? 'Диагностика импорта' : 'Import diagnostics' })
    await diagnostics.getByText(ru ? 'Не импортированные песни (2)' : 'Tracks not imported (2)', { exact: true }).click()
    await expect(diagnostics.getByText('Missing song', { exact: true })).toBeVisible()
    await expect(diagnostics.getByText('Unavailable song', { exact: true })).toBeVisible()
    await expect(diagnostics.getByText('Found song', { exact: true })).toHaveCount(0)
    await diagnostics.getByText(ru ? 'Подробности поиска и импорта' : 'Search and import details', { exact: true }).click()
    await expect(diagnostics.getByText('PROVIDER_NO_MATCH')).toBeVisible()
    const log = diagnostics.getByText(ru ? 'Файл журнала импорта' : 'Import log file', { exact: true })
    if (scenario.debug) {
      await log.click()
      await expect(diagnostics.getByText(/import-logs.*3f7c9e71.*\.json/)).toBeVisible()
    } else await expect(log).toHaveCount(0)
    await page.screenshot({ path: info.outputPath('completed-import.png') })
    await jobArticle('Interrupted JSON').getByRole('button', { name: open }).click()
    await expect(diagnostics.getByText(ru ? /Причина прежней ошибки/ : /previous error was not recorded/)).toBeVisible()
    await jobArticle('Interrupted JSON').getByRole('button', { name: ru ? 'Продолжить' : 'Resume' }).click()
    await expect(diagnostics.getByRole('alert').getByText(/IDEMPOTENCY_MISMATCH/)).toBeVisible()
    await expect(diagnostics.getByText(/Fixture artist · Missing song/)).toBeVisible()
    await page.screenshot({ path: info.outputPath('failed-import.png') })
    await page.reload()
    await jobArticle('Interrupted JSON').getByRole('button', { name: open }).click()
    await expect(diagnostics.getByRole('alert').getByText(/IDEMPOTENCY_MISMATCH/)).toBeVisible()
  })
}
