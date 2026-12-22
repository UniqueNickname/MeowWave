import type { AudioReviewDraft, AudioReviewEdit } from '../src/shared/platform'
import { expect, test } from '@playwright/test'

test('matches 36 files through the normal album search and saves only after choosing the edition', async ({ page }, info) => {
  await page.setViewportSize({ width: 980, height: 1000 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'ru')
    Reflect.set(window, 'isTauri', true)
    const requests: { name: string; args?: Record<string, unknown> }[] = []
    Reflect.set(window, 'albumImportRequests', requests)
    const artist = { id: '400', name: 'Knut Avenstroup Haugen' }
    const album = { id: '100', title: 'Lords of the Fallen (Original Soundtrack)', release_date: '2023-01-01', artist }
    const fallback = { ...album, id: 'ne-a-200' }
    const sourceTitle = 'Lords of the Fallen: (Original Soundtrack)'
    const duration = 223_400
    const tracks = Array.from({ length: 36 }, (_, index) => ({
      id: String(index + 101), title: index === 0 ? 'Anathema Phase 1' : `Soundtrack cue ${index}`, duration_ms: duration + index * 1000, album, artist,
    }))
    const idOf = (index: number) => `690be4e0-1ac6-481b-a60f-${String(index + 1).padStart(12, '0')}`
    const recording = (index: number) => ({
      id: idOf(index), title: tracks[index]!.title, duration_ms: tracks[index]!.duration_ms, artists: [artist],
      metadata: { album_title: album.title, discovery_album_id: album.id, discovery_id: tracks[index]!.id },
    })
    const rows = tracks.map((track, index) => ({
      name: `${track.title}.mp3`, file: { bytes: 1024, sha256: 'f'.repeat(64) }, modified_ms: 1,
      tags: {
        title: track.title, album: sourceTitle,
        artists: index < 24 ? [`${artist.name}, The Budapest Scoring Orchestra and Choir`] : [],
        album_artists: [artist.name], composers: [], track: 1, disc: 1, duration_ms: track.duration_ms, mbid: null, isrc: null, cover: null,
      },
      sidecars: [], issues: [],
    }))
    let draft: AudioReviewDraft = { origin: null, decisions: {}, revision: 0, confirmed: null }
    const review = () => ({ kind: 'review', rows: rows.map(() => 'ready'), draft })
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, unknown>) {
        requests.push({ name, args })
        if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
        if (name === 'auth_connect' || name === 'auth_profile') return { status: 'active', username: 'Listener', id: 'fixture', role: 'user', version: 1 }
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (name === 'download_inventory_snapshot') return { revision: 'first', items: [] }
        if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
        if (name === 'catalog_page') return { items: [], next_cursor: null, cached: false }
        if (name === 'import_metadata_lookup' && !args?.provider) return { providers: ['deezer', 'netease'] }
        if (name === 'catalog_discovery') {
          const request = args?.request as { q?: string; id?: string; offset?: number; scope?: string }
          if (request?.q === sourceTitle) return { albums: [fallback], partial: false, tracks: [] }
          if (request?.id === fallback.id) return { albums: [fallback], partial: false, tracks: tracks.slice(0, 5).map((track, index) => ({ ...track, id: `ne-t-${index + 1}`, album: fallback })) }
          if (request?.q === 'Lords of the Fallen' && !request.scope) return { albums: [album], partial: true, tracks: [] }
          if (request?.id === album.id) return request.offset === 24
            ? { albums: [], partial: false, tracks: tracks.slice(24), next_offset: null }
            : { albums: [album], partial: false, tracks: tracks.slice(0, 24), next_offset: 24 }
          return { albums: [], partial: false, tracks: [] }
        }
        if (name === 'discovery_track_states') {
          return Object.fromEntries(tracks.slice(1).map((track, index) => [track.id, { kind: 'known', recording: recording(index + 1) }]))
        }
        if (name === 'discovery_import_recording') {
          if (args?.providerId !== tracks[0]!.id || args.collectionImport !== true) throw new Error('Wrong source or import mode')
          return recording(0)
        }
        if (name === 'local_audio_scan') {
          const request = args?.request as { operation: string; indices?: number[]; revision?: number; edit?: AudioReviewEdit }
          switch (request.operation) {
            case 'pick': return { kind: 'started', id: 'album-fixture' }
            case 'resume': return { kind: 'cancelled' }
            case 'page': return { kind: 'page', offset: 0, total: rows.length, end: 'completed', items: rows }
            case 'evidence': return { kind: 'evidence', items: [] }
            case 'review': return review()
            case 'review_rows': return { kind: 'review_rows', items: request.indices?.map(i => rows[i]) }
            case 'review_edit':
              if (request.edit?.kind !== 'choose' || request.revision !== draft.revision) throw new Error('Wrong draft state')
              draft = {
                ...draft, revision: draft.revision + 1,
                decisions: { ...draft.decisions, [request.edit.index]: { origin: { kind: 'batch' }, excluded: false, choice: request.edit.choice } },
              }
              return review()
            case 'import_status': return { kind: 'import_status', job: null }
            default: return null
          }
        }
        return null
      },
      transformCallback() { return 0 },
    })
  })
  await page.goto('/#/settings/transfer')
  await page.getByRole('button', { name: 'Локальное аудио', exact: true }).click()
  await page.getByRole('button', { name: 'Выбрать папки' }).click()
  const matchButton = page.getByRole('button', { name: 'Сопоставить треки' })
  await expect(matchButton).toBeEnabled()
  const configReads = await page.evaluate(() => Reflect.get(window, 'albumImportRequests').filter((call: {name: string}) => call.name === 'import_metadata_lookup').length)
  expect(configReads).toBe(1)
  await matchButton.click()
  await expect(page.locator('[data-audio-match=ambiguous]')).toHaveCount(36)
  await page.getByRole('button', { name: 'Предпросмотр массового импорта', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Сопоставить файлы: 36' })).toBeVisible()
  const requests = () => page.evaluate(() => Reflect.get(window, 'albumImportRequests') as { name: string; args?: { request?: { operation?: string } } }[])
  const before = await requests()
  expect(before.filter(call => call.name === 'catalog_discovery')).toHaveLength(5)
  expect(before.filter(call => call.name === 'import_metadata_lookup')).toHaveLength(configReads + 1)
  expect(before.some(call => call.name === 'discovery_import_recording')).toBe(false)
  await expect(page.getByRole('button', { name: 'Сопоставить файлы: 5', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Сопоставить файлы: 36' }).scrollIntoViewIfNeeded()
  await page.screenshot({ path: info.outputPath('album-preview.png'), fullPage: true })
  await page.getByRole('button', { name: 'Сопоставить файлы: 36' }).click()
  await expect(page.getByText('Выбрано для импорта: 36', { exact: true })).toBeVisible()
  const after = await requests()
  expect(after.filter(call => call.name === 'discovery_import_recording')).toHaveLength(1)
  expect(after.some(call => call.args?.request?.operation === 'start_import')).toBe(false)
})
