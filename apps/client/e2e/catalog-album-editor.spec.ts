import { expect, test } from '@playwright/test'

const id = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`
const [groupId, firstId, secondId, artistId, artist2Id, recordingId, recording2Id] = [81, 82, 83, 84, 85, 86, 87].map(id)

for (const { role, locale, theme, width } of [
  { role: 'admin', locale: 'en', theme: 'dark', width: 1360 },
  { role: 'admin', locale: 'ru', theme: 'light', width: 390 },
  { role: 'user', locale: 'en', theme: 'light', width: 1000 },
]) {
  test(`album editor: ${role}, ${locale}, ${width}px`, async ({ page }, info) => {
    test.setTimeout(45_000)
    await page.setViewportSize({ width, height: 940 })
    await page.addInitScript(({ role, locale, theme, groupId, firstId, secondId, artistId, artist2Id, recordingId, recording2Id }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      const artists = [{ id: artistId, name: 'Twin', country: 'RU' }, { id: artist2Id, name: 'Twin', country: 'JP' }]
      const records = [
        { id: recordingId, title: 'First recording', artists: [artists[0]] },
        { id: recording2Id, title: 'Second recording', artists: [artists[1]] },
      ]
      const values = new Map<string, { id: string; entity: Record<string, unknown>; revision: string; archived: boolean }>()
      const state = (id: string, entity: Record<string, unknown>, revision = 'r1') => ({ id, entity, revision, archived: false })
      let conflict = true
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return { id: 'fixture', username: 'Listener', role, status: 'active', version: 1 }
          if (name === 'catalog_page') {
            const view = args?.view as { kind?: string; query?: string; id?: string }
            if (view?.kind === 'search') {
              return { items: records.filter(r => r.title.includes(view.query ?? '')).map(recording => ({ kind: 'recording', recording })), next_cursor: null }
            }
            const selected = values.get(view?.id ?? '')
            return { items: [], next_cursor: null, release: selected ? { id: selected.id, title: selected.entity.title, group_id: groupId, artists } : undefined }
          }
          if (name === 'playlist_page' || name === 'recommendations' || name === 'recommendation_cached') return { items: [], next_cursor: null }
          if (name === 'download_inventory_snapshot') return { revision: 'initial', items: [] }
          if (name === 'download_queue') return []
          if (name === 'followed_artists' || name === 'saved_albums') return []
          if (name === 'catalog_artwork_override' && (args?.target as { kind?: string })?.kind === 'artist') {
            return { artwork: 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAANUlEQVR4nA3HMREAMAgEQYShAg0IeCEMSr7Ey9lJttvIoosprogULUacfpZeZrlVpGkz1lkPuaUbrJRmvwMAAAAASUVORK5CYII=', locked: false }
          }
          if (name === 'catalog_artwork_admin_read') return { revision: 0, locked: false, selected: null, options: [] }
          if (name === 'catalog_artist_admin') {
            const request = args?.request as { operation: string; artist: { name: string } }
            if (request.operation === 'create') return state('20000000-0000-4000-8000-000000000009', { kind: 'artist', ...request.artist })
            return { items: request.artist || (request as { name?: string }).name === 'New guest artist' ? [] : artists.map(a => ({ ...a, external_ids: [] })), truncated: false }
          }
          if (name !== 'catalog_album_admin') return null
          if (role !== 'admin') throw Object.assign(new Error('AUTH_FORBIDDEN'), { code: 'AUTH_FORBIDDEN' })
          const r = args?.request as { operation: string; id: string; album: { current_group?: { id: string }; current_edition?: { id: string }; group?: Record<string, unknown>; edition: Record<string, unknown> } }
          if (r.operation === 'read') return values.get(r.id)
          const album = r.album
          if (album.current_edition && conflict) {
            conflict = false
            throw Object.assign(new Error('SYNC_CONFLICT'), { code: 'SYNC_CONFLICT' })
          }
          if (album.group) values.set(groupId, state(groupId, album.group))
          const target = album.current_edition?.id || (album.current_group ? secondId : firstId)
          const previous = values.get(target)
          const entity: Record<string, unknown> = { ...album.edition, kind: 'release', group_id: groupId }
          if (previous) {
            for (const key of ['tracks', 'credits'] as const) entity[key] ??= previous.entity[key]
          }
          const result = state(target, entity, previous ? 'r2' : 'r1')
          values.set(target, result)
          return result
        },
        transformCallback() { return 0 },
      })
    }, { role, locale, theme, groupId, firstId, secondId, artistId, artist2Id, recordingId, recording2Id })

    const ru = locale === 'ru'
    const create = ru ? 'Создать альбом' : 'Create album'
    const edit = ru ? 'Редактировать альбом' : 'Edit album'
    const addEdition = ru ? 'Добавить издание' : 'Add edition'
    const save = ru ? 'Сохранить' : 'Save'
    const search = ru ? 'Найти' : 'Search'
    const cover = ru ? 'Изменить обложку' : 'Change artwork'
    const more = (name: string) => ru ? `Действия для «${name}»` : `More actions for ${name}`
    await page.goto('/#/library/albums')
    await expect(page.locator('#workspace-heading')).toBeVisible()
    if (role === 'user') {
      await expect(page.getByRole('button', { name: create })).toHaveCount(0)
      await page.goto('/#/library/albums/new')
      await expect(page).not.toHaveURL(/\/library\/albums\/new/)
      await expect(page.locator('#album-editor-title')).toHaveCount(0)
      return
    }

    await page.getByRole('button', { name: create }).click()
    await expect(page).toHaveURL('/#/library/albums/new')
    const dialog = page.getByRole('article', { name: create })
    await dialog.locator('#album-editor-title').fill('Collected works')
    await dialog.locator('#album-editor-date').fill('2024-02')
    await dialog.locator('#album-editor-type').selectOption('compilation')
    const createArtist = ru ? 'Создать исполнителя' : 'Create artist'
    await dialog.getByRole('button', { name: createArtist }).click()
    const artistEditor = page.getByRole('article', { name: createArtist })
    await expect(artistEditor).toBeVisible()
    await expect(page).toHaveURL(/\/library\/artists\/new\?credit=1$/)
    await expect(dialog).toHaveCount(0)
    await artistEditor.getByRole('button', { name: ru ? 'Отмена' : 'Cancel' }).click()
    await expect(dialog.locator('#album-editor-title')).toHaveValue('Collected works')
    await dialog.getByRole('button', { name: createArtist }).click()
    await artistEditor.locator('#artist-editor-name').fill('New guest artist')
    await artistEditor.getByRole('button', { name: save, exact: true }).click()
    await expect(dialog.locator('#album-editor-title')).toHaveValue('Collected works')
    const artists = dialog.getByRole('region', { name: /Исполнители|Artists/ })
    await expect(artists.locator('#album-credit-0')).toHaveValue('New guest artist')
    for (const country of ['RU', 'JP']) {
      await artists.locator('#album-picker-artist').fill('Twin')
      await artists.getByRole('button', { name: search }).click()
      await artists.locator('li').filter({ hasText: country }).getByRole('button', { name: 'Twin' }).click()
    }
    await expect(artists.locator('img')).toHaveCount(3)
    await artists.locator('#album-credit-0').fill('Guest credit')
    await artists.locator('#album-join-0').fill(' + ')
    await artists.getByRole('listitem').first().getByRole('button', { name: ru ? /Опустить исполнителя/ : /Move artist .* down/ }).click()
    await expect(artists.locator('#album-credit-1')).toHaveValue('Guest credit')
    await expect(artists.locator('#album-join-1')).toHaveValue(' + ')
    await artists.getByRole('listitem').last().getByRole('button', { name: ru ? /Удалить исполнителя|Убрать исполнителя/ : /Remove artist/ }).click()
    await expect(artists.locator('img')).toHaveCount(2)
    await artists.scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('album-credits.png'), fullPage: true })
    const tracks = dialog.locator('details').filter({ hasText: ru ? 'Треклист (' : 'Tracklist (' })
    await tracks.locator('summary').click()
    for (const title of ['First recording', 'Second recording']) {
      await tracks.locator('#album-picker-recording').fill(title)
      await tracks.getByRole('button', { name: search }).click()
      await tracks.getByRole('button', { name: title }).click()
    }
    const numbers = tracks.getByRole('spinbutton')
    await numbers.nth(3).fill('1')
    await dialog.getByRole('button', { name: save, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(ru ? 'позиция' : 'unique')
    await numbers.nth(2).fill('2')
    await dialog.locator('details').filter({ hasText: ru ? 'Группа изданий' : 'Release group' }).locator('summary').click()
    await dialog.locator('#album-editor-first-date').fill('2023')
    const bounds = await dialog.boundingBox()
    expect(bounds!.x).toBeGreaterThanOrEqual(0)
    expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(width)
    await dialog.locator('#album-editor-title').scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('album-editor.png') })
    await dialog.getByRole('button', { name: save, exact: true }).click()
    await expect(page).toHaveURL(new RegExp(firstId!))
    await expect(page.locator('#workspace-heading')).toHaveText('Collected works')

    await page.getByRole('button', { name: more('Collected works') }).click()
    await page.getByRole('menuitem', { name: edit }).click()
    const editor = page.getByRole('article', { name: edit })
    await editor.locator('#album-editor-title').fill('Draft')
    await editor.getByRole('button', { name: ru ? 'Отмена' : 'Cancel' }).click()
    await expect(page.locator('#workspace-heading')).toHaveText('Collected works')
    await page.getByRole('button', { name: more('Collected works') }).click()
    await page.getByRole('menuitem', { name: edit }).click()
    await editor.locator('#album-editor-title').fill('Edited')
    await editor.getByRole('button', { name: save, exact: true }).click()
    await expect(editor.getByRole('alert')).toContainText(ru ? 'изменились' : 'changed')
    await editor.getByRole('button', { name: ru ? 'Загрузить с сервера' : 'Reload from server' }).click()
    await expect(editor.locator('#album-editor-title')).toHaveValue('Collected works')
    await expect(editor.locator('#album-credit-1')).toHaveValue('Guest credit')
    await expect(editor.locator('#album-join-1')).toHaveValue(/\+/)
    await editor.getByRole('button', { name: cover }).click()
    const artwork = page.getByRole('dialog', { name: ru ? 'Обложка' : 'Artwork', exact: true })
    await expect(artwork).toBeVisible()
    await artwork.getByRole('button', { name: ru ? 'Готово' : 'Done' }).click()
    await editor.getByRole('button', { name: addEdition }).click()
    const second = page.getByRole('article', { name: addEdition })
    await second.locator('#album-editor-title').fill('Deluxe edition')
    await second.getByRole('button', { name: save, exact: true }).click()
    await expect(page).toHaveURL(new RegExp(secondId!))
    await expect(page.locator('#workspace-heading')).toHaveText('Deluxe edition')
  })
}
