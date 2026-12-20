import type { AudioImportJob, AudioReviewDraft, AudioReviewEdit } from '../src/shared/platform'
import { expect, test } from '@playwright/test'

for (const profile of [
  { locale: 'en', theme: 'dark', width: 1320, role: 'user' },
  { locale: 'ru', theme: 'light', width: 540, role: 'admin' },
]) {
  test(`bulk audio review preserves choices and queues only on request (${profile.locale})`, async ({ page }, info) => {
    test.setTimeout(30_000)
    const tx = (en: string, ru: string) => profile.locale === 'ru' ? ru : en
    await page.setViewportSize({ width: profile.width, height: 960 })
    await page.addInitScript(({ locale, theme, role }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', theme)
      Reflect.set(window, 'isTauri', true)
      const calls: { name: string; operation?: string }[] = []
      Reflect.set(window, 'reviewCalls', calls)
      const count = 23
      const rows = Array.from({ length: count }, (_, i) => ({
        name: `Track ${i}.flac`, file: i === 3 ? null : { bytes: 42, sha256: 'fixture' }, modified_ms: 1,
        tags: i === 3 ? null : { title: `Track ${i}`, album: 'Edition A', artists: ['Example Artist'],
          album_artists: [], composers: [], track: i + 1, disc: 1, duration_ms: 122_000, mbid: null, isrc: null, cover: null },
        sidecars: [], issues: i === 3 ? ['unreadable'] : i === 2 ? ['duplicate'] : [],
      }))
      const flags = rows.map((_, i) => i === 3 ? 'error' : i === 2 ? 'duplicate' : 'ready')
      const empty = (): AudioReviewDraft => ({ origin: null, decisions: {}, revision: 0, confirmed: null })
      const read = (): AudioReviewDraft => JSON.parse(sessionStorage.getItem('fixture-audio-review') ?? JSON.stringify(empty()))
      const store = (draft: AudioReviewDraft) => sessionStorage.setItem('fixture-audio-review', JSON.stringify(draft))
      const result = (draft = read()) => ({ kind: 'review', rows: flags, draft })
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          const request = args?.request as { operation?: string; indices?: number[]; edit?: AudioReviewEdit; revision?: number; offer_to_storage?: boolean; action?: 'pause' | 'resume' | 'cancel' | 'retry' } | undefined
          calls.push({ name, operation: request?.operation })
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return { status: 'active', username: 'Listener', id: 'fixture', role, version: 1 }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'first', items: [] }
          if (name === 'local_audio_scan') {
            if (request?.operation === 'import_status' || request?.operation === 'start_import' || request?.operation === 'control_import') {
              const key = 'fixture-audio-import-job'
              let job: AudioImportJob | null = JSON.parse(sessionStorage.getItem(key) ?? 'null')
              if (request.operation === 'start_import') {
                const draft = read()
                if (!draft.confirmed?.length || draft.revision !== request.revision)
                  throw new Error('Confirmation required')
                job ??= { id: 'fixture-queue', revision: 1, offer_to_storage: request.offer_to_storage === true, state: 'active', total: draft.confirmed.length,
                  total_bytes: draft.confirmed.length * 42, imported: 0, imported_bytes: 0, failed: 0, canceled: 0,
                  stage: 'copying', last_error: null }
              }
              if (request.operation === 'control_import' && job && request.revision === job.revision) {
                if (request.action === 'pause') { job.state = 'paused'; job.stage = null }
                if (request.action === 'resume') {
                  job.state = 'finished'; job.stage = null
                  job.imported = job.total; job.imported_bytes = job.total_bytes
                }
                job.revision++
              }
              sessionStorage.setItem(key, JSON.stringify(job))
              return { kind: 'import_status', job }
            }
            if (request?.operation === 'pick') {
              store(empty())
              return { kind: 'started', id: 'fixture-scan' }
            }
            if (request?.operation === 'resume')
              return sessionStorage.getItem('fixture-audio-review') ? { kind: 'started', id: 'fixture-scan' } : { kind: 'cancelled' }
            if (request?.operation === 'review_rows') return { kind: 'review_rows', items: request.indices?.map(i => rows[i]) }
            if (request?.operation === 'review') return result()
            if (request?.operation === 'evidence') return { kind: 'evidence', items: [] }
            if (request?.operation === 'review_edit' && request.edit) {
              const draft = read()
              if (draft.revision !== request.revision) throw new class extends Error { code = 'AUDIO_REVIEW_CONFLICT' }()
              const decision = (index: number) => draft.decisions[index] ??= { origin: { kind: 'batch' }, choice: null, excluded: false }
              const edit = request.edit
              if (edit.kind === 'batch_origin') draft.origin = edit.value.trim() || null
              if (edit.kind === 'row_origin') decision(edit.index).origin = edit.origin.kind === 'custom' ? { kind: 'custom', value: edit.origin.value.trim() } : edit.origin
              if (edit.kind === 'choose') decision(edit.index).choice = edit.choice
              if (edit.kind === 'exclude') for (const index of edit.indices) decision(index).excluded = edit.excluded
              if (edit.kind === 'confirm') draft.confirmed = Object.entries(draft.decisions).flatMap(([index, item]) =>
                item?.choice && !item.excluded ? [{ index: Number(index), recording_id: item.choice.recording_id,
                  declared_origin: item.origin.kind === 'custom' ? item.origin.value : item.origin.kind === 'local' ? null : draft.origin }] : [])
              if (edit.kind === 'reopen') draft.confirmed = null
              draft.revision++
              store(draft)
              return result(draft)
            }
            return { kind: 'page', offset: 0, total: count, end: 'completed', items: rows }
          }
          if (name === 'catalog_page') {
            const view = args?.view as { query?: string }
            if (/^Track (?:0|1|20)$/.test(view?.query ?? '')) {
              const n = Number(view.query!.slice(6))
              return { items: ['Edition A', 'Edition B'].map((album, i) => ({
                kind: 'recording', recording: {
                  id: `cbeeafda-5f95-4a02-99d7-${String(n * 2 + i + 1).padStart(12, '0')}`,
                  title: view.query, artists: [{ name: 'Example Artist' }], duration_ms: 122_000, version_kind: 'original',
                  metadata: { album_title: album },
                },
              })), next_cursor: null, cached: false }
            }
            return { items: [], next_cursor: null, cached: view?.query === 'Pending track' }
          }
          if (name === 'import_metadata_lookup') return { providers: [] }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          if (name === 'playlist_page' || name === 'recommendations') return { items: [], next_cursor: null }
          return null
        },
        transformCallback() { return 0 },
      })
    }, profile)
    const openScan = () => page.getByRole('button', { name: tx('Local audio', 'Локальное аудио'), exact: true }).click()
    const openReview = () => page.getByRole('button', { name: tx('Bulk import preview', 'Предпросмотр массового импорта'), exact: true }).click()
    const row = (i: number) => page.locator(`[data-review-index="${i}"]`)
    const origin = (i: number) => row(i).locator('[data-review-origin]')
    const choose = async (i: number, edition: string) => {
      await row(i).getByText(tx('Choose a recording', 'Выбрать запись'), { exact: true }).click()
      const card = row(i).locator('[data-import-match]').filter({ hasText: edition })
      await card.click()
      await expect(card).toHaveAttribute('aria-pressed', 'true')
    }
    await page.goto('/#/settings/transfer')
    await openScan()
    await page.getByRole('button', { name: tx('Select audio files', 'Выбрать аудиофайлы') }).click()
    await page.getByRole('button', { name: tx('Match tracks', 'Сопоставить треки') }).click()
    await expect(page.locator('[data-audio-match=ambiguous]').first()).toBeVisible()
    await openReview()
    await expect(page.locator('[data-review-index]')).toHaveCount(20)
    await expect(origin(0)).toContainText(tx('Local file', 'Локальный файл'))
    const batchOrigin = page.locator('summary').filter({ hasText: tx('Audio source for this batch', 'Источник аудио для партии') })
    await batchOrigin.click()
    await page.getByRole('button', { name: 'Monochrome', exact: true }).click()
    await expect(origin(0)).toContainText('Monochrome')
    await row(0).getByText(tx('Change audio source for this file', 'Изменить источник этого файла')).click()
    await row(0).getByLabel(tx('Custom source name', 'Своё название источника')).fill(' Nyaa.si ')
    await row(0).getByRole('button', { name: tx('Save source', 'Сохранить источник') }).click()
    await choose(0, 'Edition B')
    await expect(origin(0)).toContainText('Nyaa.si')
    await expect(row(0).getByText(tx('Selected: Track 0 · Edition B · Example Artist', 'Выбрано: Track 0 · Edition B · Example Artist'))).toBeVisible()
    await row(0).locator('[data-import-match]').filter({ hasText: 'Edition A' }).click()
    await expect(origin(0)).toContainText('Nyaa.si')
    await row(0).locator('[data-import-match]').filter({ hasText: 'Edition B' }).click()
    await row(1).getByText(tx('Change audio source for this file', 'Изменить источник этого файла')).click()
    await row(1).getByRole('button', { name: tx('Local file', 'Локальный файл'), exact: true }).click()
    await choose(1, 'Edition A')
    await expect(origin(1)).toContainText(tx('Local file', 'Локальный файл'))
    await page.getByRole('button', { name: tx('Next page', 'Следующая страница') }).click()
    await expect(origin(20)).toContainText('Monochrome')
    await choose(20, 'Edition A')
    await page.getByLabel(tx('Audio source for this batch', 'Источник аудио для партии')).fill('My collection')
    await page.getByRole('button', { name: tx('Save source', 'Сохранить источник'), exact: true }).first().click()
    await expect(origin(20)).toContainText('My collection')
    await page.getByRole('button', { name: tx('Exclude this group', 'Исключить эту группу') }).click()
    const dialog = page.getByRole('dialog')
    await expect(dialog).toContainText('23')
    await dialog.getByRole('button', { name: tx('Cancel', 'Отмена') }).click()
    await expect(dialog).toHaveCount(0)
    await page.getByRole('button', { name: tx('Review and confirm', 'Проверить и подтвердить') }).click()
    await expect(dialog).toContainText('3')
    await dialog.getByRole('button', { name: tx('Confirm', 'Подтвердить'), exact: true }).click()
    await expect(page.getByText(tx('Selection confirmed: 3 files', 'Подтверждено файлов: 3'))).toBeVisible()
    await page.reload()
    await openScan()
    await openReview()
    await expect(page.getByText(tx('Selection confirmed: 3 files', 'Подтверждено файлов: 3'))).toBeVisible()
    await expect(origin(0)).toContainText('Nyaa.si')
    await expect(origin(1)).toContainText(tx('Local file', 'Локальный файл'))
    const draft = await page.evaluate(() => JSON.parse(sessionStorage.getItem('fixture-audio-review')!))
    expect(draft.confirmed.map((item: { index: number; declared_origin: string | null }) => [item.index, item.declared_origin])).toEqual([[0, 'Nyaa.si'], [1, null], [20, 'My collection']])
    await page.getByRole('button', { name: tx('Edit selection', 'Изменить выбор') }).click()
    if (!(await page.getByRole('button', { name: tx('Clear batch source', 'Очистить источник партии') }).isVisible())) await batchOrigin.click()
    await page.getByRole('button', { name: tx('Clear batch source', 'Очистить источник партии') }).click()
    await expect(origin(0)).toContainText('Nyaa.si')
    await row(0).getByText(tx('Change audio source for this file', 'Изменить источник этого файла')).click()
    await row(0).getByRole('button', { name: tx('Use batch source', 'Как у партии') }).click()
    await expect(origin(0)).toContainText(tx('Local file', 'Локальный файл'))
    await page.getByRole('button', { name: tx('Exclude this group', 'Исключить эту группу') }).click()
    await dialog.getByRole('button', { name: tx('Confirm', 'Подтвердить'), exact: true }).click()
    await expect(row(0).getByText(tx('Excluded', 'Исключены'), { exact: true })).toBeVisible()
    await page.getByRole('combobox', { name: tx('Show files', 'Показать файлы') }).click()
    await page.getByRole('option', { name: /Excluded \(23\)|Исключены \(23\)/ }).click()
    await page.getByRole('button', { name: tx('Include this group again', 'Вернуть эту группу') }).click()
    await dialog.getByRole('button', { name: tx('Confirm', 'Подтвердить'), exact: true }).click()
    await expect(page.getByText(tx('No files in this group.', 'В этой группе нет файлов.'), { exact: true })).toBeVisible()
    await page.getByRole('combobox', { name: tx('Show files', 'Показать файлы') }).click()
    await page.getByRole('option', { name: /All files|Все файлы/ }).click()
    await row(0).getByText(tx('Choose a recording', 'Выбрать запись'), { exact: true }).click()
    await row(0).getByLabel(tx('Track title', 'Название песни')).fill('Pending track')
    await row(0).getByRole('button', { name: tx('Find in the catalog', 'Найти в каталоге') }).click()
    await expect(row(0).getByRole('status')).toContainText(tx('partial results', 'результаты неполные'))
    await row(0).getByText(tx('Choose a recording', 'Выбрать запись'), { exact: true }).click()
    await page.getByRole('heading', { name: tx('Bulk import preview', 'Предпросмотр массового импорта') }).evaluate(el => el.scrollIntoView({ block: 'start' }))
    await page.screenshot({ path: info.outputPath('audio-bulk-review.png'), fullPage: false })
    const calls = await page.evaluate(() => Reflect.get(window, 'reviewCalls'))
    expect(calls.some((call: { name: string }) => /download_(?:start|enqueue)|import_confirm|recording_admin|storage_upload/.test(call.name))).toBe(false)
    expect(calls.some((call: { operation?: string }) => call.operation === 'start_import')).toBe(false)
    if (profile.locale === 'en') await expect(page.getByText('Preview a new catalog entry')).toHaveCount(0)
    await page.getByRole('button', { name: tx('Review and confirm', 'Проверить и подтвердить') }).click()
    await dialog.getByRole('button', { name: tx('Confirm', 'Подтвердить'), exact: true }).click()
    const storage = page.getByRole('switch', { name: tx('Also send imported copies to Storage', 'Отправить импортированные копии в Storage') })
    await expect(storage).toHaveAttribute('aria-checked', 'false')
    if (profile.locale === 'ru') await storage.click()
    await page.getByRole('button', { name: tx('Start import', 'Начать импорт'), exact: true }).click()
    const queue = page.getByRole('region', { name: tx('Background audio import', 'Фоновый импорт аудио') })
    await expect(queue.getByRole('status')).toContainText(tx('Copying and checking file', 'Копирование и проверка файла'))
    await queue.getByRole('button', { name: tx('Pause', 'Пауза'), exact: true }).click()
    await expect(queue.getByRole('status')).toContainText(tx('Paused', 'На паузе'))
    await page.reload()
    await openScan()
    await expect(queue.getByRole('status')).toContainText(tx('Paused', 'На паузе'))
    await queue.getByRole('button', { name: tx('Resume', 'Продолжить'), exact: true }).click()
    await expect(queue.getByRole('status')).toContainText(tx('Finished', 'Завершено'))
    await expect(queue.getByRole('progressbar')).toHaveAttribute('value', '3')
    await expect(queue.getByText(tx('Storage transfer requested.', 'Отправка в Storage запрошена.'))).toHaveCount(profile.locale === 'ru' ? 1 : 0)
    await queue.screenshot({ path: info.outputPath('audio-bulk-job.png') })
  })
}
