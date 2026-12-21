import { expect, test } from '@playwright/test'

const currentId = '00000000-0000-4000-8000-000000000071'
const otherId = '00000000-0000-4000-8000-000000000072'
const newId = '00000000-0000-4000-8000-000000000073'

for (const { role, lang, theme, width } of [
  { role: 'admin', lang: 'en', theme: 'dark', width: 1360 },
  { role: 'admin', lang: 'ru', theme: 'light', width: 390 },
  { role: 'user', lang: 'en', theme: 'dark', width: 1000 },
]) {
  test(`artist editor: ${role}, ${lang}, ${width}px`, async ({ page }, info) => {
    test.setTimeout(30_000)
    await page.setViewportSize({ width, height: 940 })
    await page.addInitScript(({ role, lang, theme, currentId, otherId, newId }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', lang)
      const artist = { id: currentId, name: 'Twin Artist' }
      const entity = { kind: 'artist', name: artist.name, display_name: '', aliases: [], language: null as string | null, biography: '' }
      const candidates = [{ id: otherId, name: artist.name, display_name: null, country: 'JP', external_ids: [{ provider: 'deezer', external_id: '42' }] }]
      let saved = { id: artist.id, revision: 'r1', entity, identity_discovery_ids: ['80', 'mc-b-81'], archived: false, external_ids: [{ provider: 'musicbrainz', external_id: '00000000-0000-4000-8000-000000000074' }] }
      let exactLinkCount = 0
      Reflect.set(window, 'meowTestLinkCount', () => exactLinkCount)
      let validated = false
      let firstUpdate = true
      const plan = { plan_id: 'preview-id', target: saved, preserves_references: true, expires_at_ms: 9999999999999 }
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return { id: 'fixture', username: 'Listener', role, status: 'active', version: 1 }
          if (name === 'followed_artists') return [artist]
          if (name === 'catalog_page' || name === 'playlist_page' || name === 'recommendations' || name === 'recommendation_cached') return { items: [], next_cursor: null }
          if (name === 'download_inventory_snapshot') return { revision: 'initial', items: [] }
          if (name === 'download_queue') return []
          if (name === 'catalog_artist_profile') return { id: args?.id, name: saved.entity.display_name || saved.entity.name, biography: saved.entity.biography, language: saved.entity.language }
          if (name === 'catalog_artwork_admin_read') return { revision: 0, locked: false, selected: null, options: [] }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name !== 'catalog_artist_admin') return null
          if (role !== 'admin') throw Object.assign(new Error('AUTH_FORBIDDEN'), { code: 'AUTH_FORBIDDEN' })
          const request = args?.request as { id?: string; operation: string; artist?: typeof entity; expected_revision?: string; plan_id?: string; candidate_id?: string; expected_discovery_ids?: string[] }
          switch (request.operation) {
            case 'read': return saved.id === request.id ? saved : null
            case 'preview_exact_link':
              if (request.candidate_id !== 'ne-b-91') throw Object.assign(new Error('ARTIST_NOT_FOUND'), { code: 'ARTIST_NOT_FOUND' })
              return { candidate_id: request.candidate_id, candidate_name: 'Twin Artist from NetEase', discovery_ids: saved.identity_discovery_ids }
            case 'confirm_exact_link':
              if (request.candidate_id !== 'ne-b-91' || request.expected_discovery_ids?.join('/') !== '80/mc-b-81') throw Object.assign(new Error('SYNC_CONFLICT'), { code: 'SYNC_CONFLICT' })
              exactLinkCount++
              saved.identity_discovery_ids = [...saved.identity_discovery_ids, request.candidate_id]
              return { candidate_id: request.candidate_id }
            case 'duplicates': return { items: candidates, truncated: false }
            case 'create':
              saved = { ...saved, id: newId, entity: { ...entity, ...request.artist }, revision: 'r1', external_ids: [], identity_discovery_ids: [] }
              return saved
            case 'update':
              if (firstUpdate) {
                firstUpdate = false
                saved = { ...saved, revision: 'r2' }
                throw Object.assign(new Error('SYNC_CONFLICT'), { code: 'SYNC_CONFLICT' })
              }
              if (request.id !== saved.id || request.expected_revision !== saved.revision) throw Object.assign(new Error('SYNC_CONFLICT'), { code: 'SYNC_CONFLICT' })
              saved = { ...saved, entity: { ...entity, ...request.artist }, revision: 'r3' }
              return saved
            case 'preview_archive': return { ...plan, validated: false }
            case 'validate_archive':
              validated = request.plan_id === plan.plan_id
              return { ...plan, validated }
            case 'archive':
              if (!validated) throw Object.assign(new Error('SYNC_CONFLICT'), { code: 'SYNC_CONFLICT' })
              saved = { ...saved, archived: true }
              return saved
            default: throw Object.assign(new Error('VALIDATION_FAILED'), { code: 'VALIDATION_FAILED' })
          }
        },
        transformCallback() { return 0 },
      })
    }, { role, lang, theme, currentId, otherId, newId })

    const ru = lang === 'ru'
    const edit = ru ? 'Редактировать исполнителя' : 'Edit artist'
    const create = ru ? 'Создать исполнителя' : 'Create artist'
    const save = ru ? 'Сохранить' : 'Save'
    await page.goto('/')
    await page.getByRole('button', { name: 'Twin Artist', exact: true }).click()
    await expect(page.locator('#workspace-heading')).toHaveText('Twin Artist')
    await page.getByRole('button', { name: ru ? 'Действия для «Twin Artist»' : 'More actions for Twin Artist' }).click()
    if (role === 'user') {
      await expect(page.getByRole('menuitem', { name: edit })).toHaveCount(0)
      await page.keyboard.press('Escape')
      await page.evaluate(() => { location.hash = '#/library/artists' })
      await expect(page.getByRole('button', { name: create })).toHaveCount(0)
      await page.goto(`/#/artist/${currentId}/edit`)
      await expect(page).not.toHaveURL(/\/edit$/)
      await expect(page.locator('#artist-editor-name')).toHaveCount(0)
      return
    }
    await page.getByRole('menuitem', { name: edit }).click()
    const dialog = page.getByRole('article', { name: edit })
    const display = dialog.locator('#artist-editor-display')
    await display.fill('Draft name')
    await dialog.getByRole('button', { name: ru ? 'Отмена' : 'Cancel' }).click()
    await expect(dialog).toHaveCount(0)
    await expect(page.locator('#workspace-heading')).toHaveText('Twin Artist')
    await page.getByRole('button', { name: ru ? 'Действия для «Twin Artist»' : 'More actions for Twin Artist' }).click()
    await page.getByRole('menuitem', { name: edit }).click()
    await expect(display).toHaveValue('')
    const extras = ru ? 'Дополнительные действия' : 'More artist actions'
    await dialog.getByText(extras, { exact: true }).click()
    await expect(dialog.getByText(/musicbrainz:/)).toBeVisible()
    await dialog.getByRole('button', { name: ru ? 'Изменить обложку' : 'Change artwork' }).click()
    const cover = page.getByRole('dialog', { name: ru ? 'Обложка' : 'Artwork', exact: true })
    await expect(cover).toBeVisible()
    await cover.getByRole('button', { name: ru ? 'Готово' : 'Done' }).click()
    await expect(cover).toHaveCount(0)
    const links = ru ? 'Профили источников' : 'Source profiles'
    const previewLink = ru ? 'Проверить профиль' : 'Check profile'
    await dialog.getByText(links, { exact: true }).click()
    await expect(dialog.getByText('Deezer: 80')).toBeVisible()
    const exact = dialog.locator('#artist-link-id')
    await exact.fill('123')
    await dialog.getByRole('button', { name: previewLink }).click()
    await expect(dialog.getByRole('alert')).toContainText(ru ? 'не найден' : 'No profile')
    await exact.fill('91')
    await dialog.getByRole('button', { name: previewLink }).click()
    await expect(dialog.getByText('Twin Artist from NetEase')).toBeVisible()
    const previewPath = info.outputPath('exact-profile-preview.png')
    await dialog.screenshot({ path: previewPath })
    await info.attach('exact-profile-preview', { path: previewPath, contentType: 'image/png' })
    await dialog.getByRole('button', { name: ru ? 'Отмена' : 'Cancel', exact: true }).first().click()
    await expect(dialog.getByText('Twin Artist from NetEase')).toHaveCount(0)
    expect(await page.evaluate(() => Reflect.get(window, 'meowTestLinkCount')())).toBe(0)
    await dialog.getByRole('button', { name: previewLink }).click()
    await dialog.getByRole('button', { name: ru ? 'Присоединить профиль' : 'Link profile' }).click()
    await expect(dialog).toHaveCount(0)
    expect(await page.evaluate(() => Reflect.get(window, 'meowTestLinkCount')())).toBe(1)
    await expect(page.locator('#workspace-heading')).toHaveText('Twin Artist')
    await page.getByRole('button', { name: ru ? 'Действия для «Twin Artist»' : 'More actions for Twin Artist' }).click()
    await page.getByRole('menuitem', { name: edit }).click()
    await dialog.getByText(links, { exact: true }).click()
    await expect(dialog.getByText('NetEase Cloud Music: 91')).toBeVisible()
    await display.fill('Stage Name')
    await dialog.getByRole('button', { name: save, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(ru ? 'изменилась' : 'changed')
    await expect(display).toHaveValue('Stage Name')
    await dialog.getByRole('button', { name: ru ? 'Загрузить с сервера' : 'Reload from server' }).click()
    await display.fill('Stage Name')
    await dialog.locator('#artist-editor-language').fill('ja')
    await dialog.locator('#artist-editor-biography').fill('Text about the artist.')
    const bounds = await dialog.boundingBox()
    expect(bounds).not.toBeNull()
    expect(bounds!.x).toBeGreaterThanOrEqual(0)
    expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(width)
    await page.screenshot({ path: info.outputPath('artist-edit.png') })
    await dialog.getByRole('button', { name: save, exact: true }).click()
    await expect(page.locator('#workspace-heading')).toHaveText('Stage Name')
    await page.getByText(ru ? 'Биография' : 'Biography', { exact: true }).click()
    await expect(page.getByText('Text about the artist.')).toHaveAttribute('lang', 'ja')

    await page.evaluate(() => { location.hash = '#/library/artists' })
    await page.getByRole('button', { name: create }).click()
    await expect(page).toHaveURL('/#/library/artists/new')
    const creation = page.getByRole('article', { name: create })
    await creation.locator('#artist-editor-name').fill('Twin Artist')
    await creation.getByRole('button', { name: save, exact: true }).click()
    await expect(creation.getByText(ru ? 'Исполнители с таким же именем' : 'Artists with the same name')).toBeVisible()
    await expect(creation.getByText(/deezer: 42/)).toBeVisible()
    await creation.getByRole('checkbox').check()
    await creation.getByRole('button', { name: save, exact: true }).click()
    await expect(page).toHaveURL(new RegExp(newId))
    await expect(page.locator('#workspace-heading')).toHaveText('Twin Artist')
    await page.getByRole('button', { name: ru ? 'Действия для «Twin Artist»' : 'More actions for Twin Artist' }).click()
    await page.getByRole('menuitem', { name: edit }).click()
    await dialog.getByText(extras, { exact: true }).click()
    const archive = ru ? 'Деактивировать исполнителя' : 'Deactivate artist'
    await dialog.getByRole('button', { name: archive, exact: true }).click()
    await expect(dialog.getByText(ru ? 'Деактивировать именно этого исполнителя?' : 'Deactivate this exact artist?')).toBeVisible()
    await dialog.getByRole('button', { name: archive, exact: true }).click()
    await expect(dialog).toHaveCount(0)
    await expect(page).toHaveURL(new RegExp(newId))
  })
}
