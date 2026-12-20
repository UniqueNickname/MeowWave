import { Buffer } from 'node:buffer'
import { expect, test } from '@playwright/test'

const recordId = '10000000-0000-4000-8000-000000000001'
const albumId = '10000000-0000-4000-8000-000000000002'
const artistId = '10000000-0000-4000-8000-000000000003'
const otherAlbumId = '10000000-0000-4000-8000-000000000004'

for (const { role, locale, theme, width } of [
  { role: 'admin', locale: 'en', theme: 'dark', width: 1360 },
  { role: 'admin', locale: 'ru', theme: 'light', width: 390 },
  { role: 'user', locale: 'en', theme: 'dark', width: 1000 },
]) {
  test(`recording editor: ${role}, ${locale}, ${width}px`, async ({ page }, info) => {
    test.setTimeout(45_000)
    await page.setViewportSize({ width, height: 940 })
    await page.addInitScript(({ role, locale, theme, recordId, albumId, artistId, otherAlbumId }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      const artist = { id: artistId, name: 'Local artist' }
      const guest = { id: '10000000-0000-4000-8000-000000000009', name: 'Guest artist' }
      const image = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAANUlEQVR4nA3HMREAMAgEQYShAg0IeCEMSr7Ey9lJttvIoosprogULUacfpZeZrlVpGkz1lkPuaUbrJRmvwMAAAAASUVORK5CYII='
      const album = { id: albumId, title: 'Local album', artists: [artist] }
      const recording = { id: recordId, title: 'Original live song', duration_ms: 190000, version_kind: 'live', artists: [artist], disc: 1, position: 1 }
      const tracks = [recording]
      const editions = [
        { release_id: albumId, title: album.title, revision: 'a1', archived: false, positions: [{ disc: 1, position: 1, locked: false }] },
        { release_id: otherAlbumId, title: 'Protected edition', revision: 'a2', archived: false, positions: [{ disc: 1, position: 3, locked: true }] },
      ]
      const credits = [{ artist_id: artistId, role: 'credited' }]
      let artworkRevision = 0
      let attempts = 0
      let lastCreationDuration = 0
      Reflect.set(window, '__recordingTest', {
        attempts: () => attempts,
        duration: () => lastCreationDuration,
        artwork: () => artworkRevision,
      })
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return { id: 'fixture', username: 'Listener', role, status: 'active', version: 1 }
          if (name === 'catalog_page') {
            if ((args?.view as { kind?: string })?.kind === 'release')
              return { release: album, items: tracks.map(recording => ({ kind: 'recording', recording })), next_cursor: null }
            return { items: [], next_cursor: null }
          }
          if (name === 'recommendations' || name === 'recommendation_cached' || name === 'playlist_page') return { items: [], next_cursor: null }
          if (name === 'download_inventory_snapshot') return { revision: 'initial', items: [] }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          if (name === 'catalog_album_admin') return { id: albumId, revision: 'a1', archived: false, entity: { kind: 'release', title: album.title, tracks, credits: [{ artist_id: artistId, credited_name: 'Local artist', joinphrase: '' }] } }
          if (name === 'catalog_artist_admin') return { items: [{ ...guest, external_ids: [], country: 'JP' }], truncated: false }
          if (name === 'catalog_artist_profile') return { ...(args?.id === artistId ? artist : guest), artwork: 'https://cdn-images.dzcdn.net/example.png' }
          if (name === 'discovery_artwork') return image
          if (name === 'catalog_artwork_override' && (args?.target as { kind?: string })?.kind === 'recording') return { artwork: artworkRevision ? image : null }
          if (name === 'catalog_artwork_admin_read') return { revision: artworkRevision, locked: false, selected: artworkRevision ? 'upload' : null, options: [] }
          if (name === 'catalog_artwork_admin_upload') {
            const target = args?.target as { kind?: string; id?: string }
            if (target?.kind !== 'recording' || !target?.id) throw new Error('wrong artwork target')
            if (attempts++ === 0) throw new Error('Storage unavailable')
            artworkRevision++
            return { revision: artworkRevision, locked: false, selected: 'upload', options: [] }
          }
          if (name !== 'catalog_recording_admin') return null
          if (role !== 'admin') throw Object.assign(new Error('AUTH_FORBIDDEN'), { code: 'AUTH_FORBIDDEN' })
          const req = args?.request as {
            operation: string
            draft?: { recording: { title: string; aliases: string[]; version_kind: string; duration_ms?: number }; current_recording?: { id: string }; placements: { release_id: string; positions: { disc: number; position: number }[] }[] }
          }
          if (req.operation === 'read') return {
            id: String((req as { id?: string }).id ?? recording.id), revision: 'v1', archived: false, placements: editions,
            credit_names: { [artistId]: artist.name },
            entity: { ...(tracks.find(track => track.id === (req as { id?: string }).id) ?? recording), kind: 'recording', aliases: [], credits },
          }
          const draft = req.draft!
          if (req.operation === 'preview') {
            return { changes: draft.placements.map(p => ({ ...p, title: album.title, before: draft.current_recording ? editions[0]!.positions : [], after: p.positions })) }
          }
          if (draft.current_recording) recording.title = draft.recording.title
          else {
            lastCreationDuration = draft.recording.duration_ms ?? 0
            tracks.push({ ...recording, ...draft.recording, duration_ms: lastCreationDuration, id: '10000000-0000-4000-8000-000000000005', position: 2 })
          }
          return { id: draft.current_recording?.id ?? tracks[1]?.id }
        },
        transformCallback() { return 0 },
      })
    }, { role, locale, theme, recordId, albumId, artistId, otherAlbumId })
    const ru = locale === 'ru'
    const create = ru ? 'Создать песню' : 'Create song'
    const edit = ru ? 'Редактировать песню' : 'Edit song'
    const save = ru ? 'Сохранить' : 'Save'
    const preview = ru ? 'Предпросмотр' : 'Preview'
    const action = (name: string) => ru ? `Действия для «${name}»` : `More actions for ${name}`
    await page.goto(`/#/album/${albumId}?title=Local+album`)
    await page.getByRole('button', { name: action('Original live song') }).click()
    if (role === 'user') {
      await expect(page.getByRole('menuitem', { name: edit })).toHaveCount(0)
      await page.goto(`/#/song/${recordId}/edit`)
      await expect(page).not.toHaveURL(/\/song\//)
      await expect(page.locator('#recording-editor-title')).toHaveCount(0)
      return
    }

    await page.getByRole('menuitem', { name: edit }).click()
    const editor = page.getByRole('article', { name: edit })
    await expect(page).toHaveURL(`/#/song/${recordId}/edit`)
    await expect(page.getByRole('dialog', { name: edit })).toHaveCount(0)
    await editor.locator('#recording-editor-title').fill('Edited live song')
    await expect(editor.getByText(/3:10/)).toBeVisible()
    const placements = editor.locator('details').filter({ hasText: ru ? 'Издания и позиции' : 'Editions and positions' })
    await placements.locator('summary').click()
    const locked = placements.getByRole('region', { name: 'Protected edition' })
    await expect(locked.getByRole('spinbutton').nth(0)).toBeDisabled()
    await placements.getByRole('region', { name: 'Local album' }).getByRole('spinbutton').nth(0).fill('2')
    await editor.getByRole('button', { name: preview, exact: true }).click()
    await expect(editor.getByText(ru ? 'диск 1, № 1 → диск 2, № 1' : 'disc 1, track 1 → disc 2, track 1')).toBeVisible()
    await page.screenshot({ path: info.outputPath('recording-preview.png') })
    await editor.getByRole('button', { name: ru ? 'Отмена' : 'Cancel' }).click()
    await expect(page.getByRole('button', { name: action('Original live song') })).toBeVisible()
    await page.getByRole('button', { name: action('Original live song') }).click()
    await page.getByRole('menuitem', { name: edit }).click()
    await expect(editor.locator('#recording-editor-title')).toHaveValue('Original live song')
    await editor.locator('#recording-editor-title').fill('Edited live song')
    await editor.getByRole('button', { name: preview, exact: true }).click()
    await editor.getByRole('button', { name: save, exact: true }).click()
    await expect(page.getByRole('button', { name: action('Edited live song') })).toBeVisible()

    await page.getByRole('button', { name: action('Local album') }).click()
    await page.getByRole('menuitem', { name: create }).click()
    const creation = page.getByRole('article', { name: create })
    await expect(page).toHaveURL(`/#/album/${albumId}/song/new`)
    await creation.locator('#recording-editor-title').fill('Brand new version')
    await expect(creation.getByText('Local artist', { exact: true })).toBeVisible()
    const artists = creation.getByRole('region', { name: /Исполнители|Artists/ })
    await expect(artists.locator('img')).toHaveCount(1)
    await artists.locator('#album-picker-artist').fill('Guest artist')
    await artists.locator('#album-picker-artist').press('Enter')
    await artists.getByRole('button', { name: 'Guest artist' }).click()
    await expect(artists.getByText('Guest artist', { exact: true })).toBeVisible()
    await expect(artists.locator('img')).toHaveCount(2)
    await creation.locator('#recording-editor-duration').fill('3:24')
    const file = {
      name: 'recording-cover.png', mimeType: 'image/png',
      buffer: Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAANUlEQVR4nA3HMREAMAgEQYShAg0IeCEMSr7Ey9lJttvIoosprogULUacfpZeZrlVpGkz1lkPuaUbrJRmvwMAAAAASUVORK5CYII=', 'base64'),
    }
    const cover = creation.getByRole('region', { name: ru ? 'Обложка песни' : 'Song artwork' })
    const upload = cover.getByRole('button', { name: ru ? /Загрузить изображение/ : /Upload an image/ })
    await expect(upload).toBeVisible()
    await cover.locator('input[type="file"]').setInputFiles(file)
    const img = cover.getByRole('img')
    await expect(img).toBeVisible()
    await expect.poll(() => img.evaluate((element: HTMLImageElement) => element.naturalWidth)).toBeGreaterThan(0)
    await expect(upload).toHaveCount(0)
    await cover.getByRole('button', { name: ru ? 'Убрать обложку' : 'Remove artwork' }).click()
    await expect(upload).toBeFocused()
    await expect(img).toHaveCount(0)
    await cover.locator('input[type="file"]').setInputFiles(file)
    await expect(creation.getByText('recording-cover.png')).toBeVisible()
    await creation.locator('#recording-page-heading').scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('recording-page.png'), fullPage: true })
    await creation.getByRole('button', { name: preview, exact: true }).click()
    await expect(creation.getByRole('region', { name: ru ? 'Перед сохранением' : 'Review changes' }).getByText('Local album', { exact: true })).toBeVisible()
    await creation.getByRole('button', { name: save, exact: true }).click()
    await expect(creation.getByRole('alert')).toContainText(ru ? 'Песня сохранена' : 'The song was saved')
    await creation.getByRole('button', { name: ru ? 'Повторить загрузку обложки' : 'Retry artwork upload' }).click()
    await expect(page.getByRole('button', { name: action('Brand new version') })).toHaveCount(1)
    const result = await page.evaluate(() => {
      const testState = Reflect.get(window, '__recordingTest')
      return { duration: testState.duration(), attempts: testState.attempts(), artwork: testState.artwork() }
    })
    expect(result).toEqual({ duration: 204_000, attempts: 2, artwork: 1 })
    await page.getByRole('button', { name: action('Brand new version') }).click()
    await expect(page.getByRole('menuitem', { name: ru ? 'Изменить обложку' : 'Change artwork' })).toHaveCount(0)
    await page.getByRole('menuitem', { name: edit }).click()
    await expect(page).toHaveURL(/\/song\/[^/]+\/edit$/)
    const savedCover = editor.getByRole('region', { name: ru ? 'Обложка песни' : 'Song artwork' })
    await expect(savedCover.getByRole('img')).toBeVisible()
    const remove = savedCover.getByRole('button', { name: ru ? 'Убрать обложку' : 'Remove artwork' })
    await remove.click()
    await expect(savedCover.getByRole('button', { name: ru ? /Загрузить изображение/ : /Upload an image/ })).toBeVisible()
    await editor.getByRole('button', { name: ru ? 'Отмена' : 'Cancel' }).click()
    await expect(page.getByRole('button', { name: action('Brand new version') })).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, '__recordingTest').artwork())).toBe(1)
  })
}
