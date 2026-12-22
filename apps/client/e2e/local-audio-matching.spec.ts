import { expect, test } from '@playwright/test'

for (const profile of [{ role: 'admin', locale: 'ru', theme: 'light', width: 530 }, { role: 'user', locale: 'en', theme: 'dark', width: 1360 }]) {
  test(`local audio review is read-only until the existing editor: ${profile.role}`, async ({ page }, info) => {
    const ru = profile.locale === 'ru'
    await page.setViewportSize({ width: profile.width, height: 1000 })
    await page.addInitScript(({ role, locale, theme }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', theme)
      Reflect.set(window, 'isTauri', true)
      const requests: { name: string; args?: Record<string, unknown> }[] = []
      Reflect.set(window, 'matchingRequests', requests)
      const attempts = new Map<string, number>()
      const source = { id: 'album-fixture-id', title: 'The Local Album', artists: [] }
      const row = (title: string, mbid: string | null) => ({
        name: `${title}.flac`, file: { bytes: 100, sha256: 'd'.repeat(64) }, modified_ms: 5,
        tags: { title, album: 'The Local Album', artists: ['Aikko'], album_artists: [], composers: [],
          duration_ms: 124_321, mbid, isrc: null, cover: null, disc: 1, track: 1 },
        sidecars: [], issues: [],
      })
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          requests.push({ name, args })
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return { status: 'active', username: 'Listener', id: 'fixture', role, version: 1 }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'first', items: [] }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          if (name === 'local_audio_scan') {
            const op = (args?.request as { operation: string }).operation
            if (op === 'pick') return { kind: 'started', id: 'fixture-scan' }
            if (op === 'evidence') return { kind: 'evidence', items: [{ index: 1, id: 'existing', title: 'Second', artists: ['Aikko'], duration: 124321 }] }
            return { kind: 'page', offset: 0, total: 6, end: 'completed', items: [
              row('First', 'e8029ed9-1d80-42d8-bb44-9e0cb214191d'), row('Second', null), row('Third', null), row('Fourth', null), row('Fifth', null), row('Sixth', null),
            ] }
          }
          if (name === 'catalog_discovery') return { albums: [], artists: [], tracks: [], partial: false, next_offset: null }
          if (name === 'catalog_page') {
            const target = args?.view as { query?: string; filter?: string } | undefined
            if (target?.query?.startsWith('mbid:')) {
              return { items: [{ kind: 'recording', recording: { id: 'confirmed', title: 'First', artists: [{ id: 'artist', name: 'Aikko' }], duration_ms: 124321, version_kind: 'original' } }], cached: false }
            }
            const items = target?.filter === 'release' ? [{ kind: 'release', release: source }] : []
            return { items, next_cursor: null, cached: false }
          }
          if (name === 'catalog_album_admin' && (args?.request as { operation?: string })?.operation === 'read') {
            return { id: source.id, revision: 1, entity: { ...source, credits: [{ artist_id: 'artist', credited_name: 'Aikko' }] }, archived: false }
          }
          if (name === 'import_metadata_lookup') {
            if (!args?.provider) return { providers: ['deezer', 'monochrome'] }
            const key = `${args.provider}:${args.title}`
            const attempt = (attempts.get(key) ?? 0) + 1
            attempts.set(key, attempt)
            if (attempt === 1 && (args.title === 'Fourth' || (args.provider === 'deezer' && ['Fifth', 'Sixth'].includes(String(args.title)))))
              throw new Error('SERVICE_UNAVAILABLE')
            if (args.title === 'Sixth') return { tracks: [{
              id: 'mc-t-5', title: 'Sixth', artist: { name: 'Aikko' }, duration_ms: 124321,
            }] }
            return { tracks: [] }
          }
          if (name === 'playlist_page' || name === 'recommendations') return { items: [], next_cursor: null }
          return null
        },
        transformCallback() { return 0 },
      })
    }, profile)
    await page.goto('/#/settings/transfer')
    await page.getByRole('button', { name: ru ? 'Локальное аудио' : 'Local audio', exact: true }).click()
    await page.getByRole('button', { name: ru ? 'Выбрать аудиофайлы' : 'Select audio files' }).click()
    await page.getByRole('button', { name: ru ? 'Сопоставить треки' : 'Match tracks' }).click()
    await expect(page.locator('[data-audio-match=unique]')).toBeVisible()
    await expect(page.locator('[data-audio-match=duplicate]')).toBeVisible()
    await expect(page.locator('[data-audio-match=unknown]')).toHaveCount(2)
    await expect(page.locator('[data-audio-match=unknown]').last()).toHaveText(ru ? 'У ответивших источников совпадений нет' : 'No match from the sources that responded')
    await expect(page.locator('[data-audio-match=ambiguous]')).toBeVisible()
    await expect(page.locator('[data-audio-match=pending]')).toHaveText(ru ? 'Не все источники ответили' : 'Some sources did not respond')
    await expect(page.getByRole('button', { name: ru ? 'Повторить незавершённый поиск' : 'Retry incomplete search' })).toBeVisible()
    if (profile.role === 'admin') {
      await page.getByText('Предпросмотр новой записи каталога', { exact: true }).click()
      await page.getByRole('button', { name: 'Найти альбом в каталоге' }).click()
      await page.screenshot({ path: info.outputPath('local-matching-admin.png'), fullPage: true })
      await page.getByRole('button', { name: 'The Local Album' }).click()
      await expect(page.locator('#recording-editor-title')).toHaveValue('Third')
      await expect(page.locator('#recording-editor-duration')).toHaveValue('124.321')
      await page.goBack()
      await expect(page.locator('[data-audio-match=unknown]')).toHaveCount(2)
    } else {
      await expect(page.getByText('Preview a new catalog entry')).toHaveCount(0)
      await page.screenshot({ path: info.outputPath('local-matching-user.png'), fullPage: true })
    }
    await page.getByRole('button', { name: ru ? 'Повторить незавершённый поиск' : 'Retry incomplete search' }).click()
    await expect(page.locator('[data-audio-match=pending]')).toHaveCount(0)
    await expect(page.locator('[data-audio-match=unknown]')).toHaveCount(3)
    await expect(page.locator('[data-audio-match=ambiguous]')).toBeVisible()
    const requests = await page.evaluate(() => Reflect.get(window, 'matchingRequests'))
    for (const title of ['Third', 'Sixth']) {
      expect(requests.filter((request: { name: string; args?: { title?: string } }) =>
        request.name === 'import_metadata_lookup' && request.args?.title === title)).toHaveLength(2)
    }
    expect(requests.some((request: { name: string }) => /download_(?:start|enqueue)|import_confirm|recording_admin/.test(request.name))).toBe(false)
  })
}
