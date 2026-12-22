import { expect, test } from '@playwright/test'

const artistId = '321305ac-7f31-4e9a-895b-50b2af271288'
const fixture = {
  released: ['3214', 'mc-a-55'],
  cover: 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jqlsAAAAASUVORK5CYII=',
}

for (const scenario of [
  { theme: 'dark', locale: 'en', width: 1120, role: 'admin', input: 'drag', blocked: null },
  { theme: 'light', locale: 'ru', width: 530, role: 'admin', input: 'keyboard', blocked: null },
  { theme: 'dark', locale: 'en', width: 1120, role: 'admin', input: 'drag', blocked: 'duration' },
  { theme: 'light', locale: 'ru', width: 530, role: 'admin', input: 'keyboard', blocked: 'edition' },
  { theme: 'dark', locale: 'en', width: 920, role: 'admin', input: 'drag', blocked: 'unavailable' },
  { theme: 'dark', locale: 'en', width: 1120, role: 'user', input: 'none', blocked: null },
  { theme: 'dark', locale: 'en', width: 730, role: 'user', input: 'orphan', blocked: null },
  { theme: 'dark', locale: 'en', width: 1050, role: 'user', input: 'guest', blocked: null },
] as const) {
  test(`merges only after review of artist releases (${scenario.blocked ?? scenario.input})`, async ({ page }, info) => {
    test.setTimeout(35_000)
    await page.setViewportSize({ width: scenario.width, height: 1050 })
    await page.emulateMedia({ reducedMotion: scenario.locale === 'ru' ? 'reduce' : 'no-preference' })
    const requests: Record<string, unknown>[] = []
    const personalHidden = new Set(scenario.blocked === 'edition' ? ['ne-a-7'] : [])
    let rejectHideOnce = scenario.blocked === 'edition'
    const visibilityWrites: { release_id: string; hidden: boolean }[] = []
    await page.exposeFunction('personalVisibility', (change?: { release_id: string; hidden: boolean }) => {
      if (change) {
        visibilityWrites.push(change)
        if (change.hidden && rejectHideOnce) {
          rejectHideOnce = false
          throw new Error('fixture visibility write failed')
        }
        const id = change.release_id === 'mc-a-55' ? 'ne-a-7' : change.release_id
        if (change.hidden) personalHidden.add(id)
        else personalHidden.delete(id)
      }
      return [...personalHidden]
    })
    await page.exposeFunction('recordMergeRequest', (request: Record<string, unknown>) => { requests.push(request) })
    await page.addInitScript(({ theme, locale, role, input, blocked, artistId, fixture }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      const user = { status: 'active', username: 'Listener', id: 'fixture', role, version: 1 }
      const artist = { id: artistId, name: 'Fixture Artist', artwork: null }
      const first = { id: fixture.released[0], artist, title: 'First English title', artwork: fixture.cover, release_type: 'album', release_date: '2025-02-01' }
      const guestHost = { id: '995', name: 'Main artist of guest release', artwork: null }
      const other = { id: fixture.released[1], artist: input === 'guest' ? guestHost : artist, title: 'Второе название', artwork: fixture.cover, release_type: 'single', release_date: '2025-02-02' }
      const empty = { artists: [artist], albums: [], partial: false, next_offset: null }
      const track = (id: string, title: string, album: typeof first | null) => ({ id, title, album, artist, duration_ms: 180_000 })
      const tracks = [
        track('1001', 'Visible fixture track', first),
        ...(input === 'guest' ? [{
          ...track('1002', 'Hideable fixture track', other), artist: guestHost, contributors: [artist],
        }] : [track('1002', 'Hideable fixture track', { ...other, id: 'ne-a-7' })]),
        track('1003', 'Loose fixture track', null),
        track('1004', 'Off-discography fixture track', { ...other, id: '9999' }),
      ]
      let merged: string | undefined
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return user
          if (name === 'catalog_artist_profile') return artist
          if (name === 'catalog_page') return { items: [], next_cursor: null, cached: false }
          if (name === 'catalog_discovery') return {
            ...empty,
            tracks: role === 'user' ? tracks : [],
            albums: merged ? [{ ...first, title: merged }] : input === 'orphan' && sessionStorage.getItem('fixture.offline') ? [first] : [first, other],
            manual_release_merge_ids: merged ? { [first.id!]: first.id } : { [first.id!]: first.id, [other.id!]: other.id },
          }
          if (name === 'artist_release_visibility') {
            const hidden = await Reflect.get(window, 'personalVisibility')(args?.change)
            return {
              release_visibility_ids: { [first.id!]: first.id, [other.id!]: other.id, 'ne-a-7': other.id },
              hidden_releases: (hidden as string[]).map((id) => {
                const release = id === first.id ? first : other
                return { release_id: id, title: release.title, release_type: release.release_type, release_date: release.release_date }
              }),
            }
          }
          if (name === 'catalog_release_equivalence') {
            const request = args?.request as { operation: string; release_ids: string[]; retained_title_release_id?: string }
            await Reflect.get(window, 'recordMergeRequest')(request)
            if (request.operation === 'preview') {
              if (blocked === 'unavailable') throw new Error('METADATA_UNAVAILABLE')
              return {
                release_ids: request.release_ids, revision: 0, preview_fingerprint: 'fixture-revision',
                options: (blocked ? [other, first] : [first, other]).map(release => ({
                  release_id: release.id, title: release.title, release_type: release.release_type,
                  release_date: release.release_date, artwork: release.artwork, provider: release === other ? 'monochrome' : 'deezer',
                })),
                ...(blocked ? { merge_blocker: { kind: blocked, duration_differences: [
                  { disc: 1, position: 4, title: 'Fleeting Lullaby', durations_ms: [193_051, 173_373] },
                ] } } : {}),
              }
            }
            if (request.retained_title_release_id !== first.id && request.retained_title_release_id !== other.id) throw new Error('VALIDATION_FAILED')
            merged = request.retained_title_release_id === first.id ? first.title : other.title
            return { release_ids: request.release_ids, retained_title_release_id: request.retained_title_release_id, revision: 1 }
          }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'first', items: [] }
          if (name === 'playlist_page') return { items: [], next_cursor: null, cached: false }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          return null
        },
        transformCallback() { return 0 },
      })
    }, { ...scenario, artistId, fixture })

    await page.goto(`/#/artist/${artistId}`)
    const login = page.locator('#auth-username')
    if (await login.isVisible()) {
      await login.fill('Listener')
      await page.locator('#auth-password').fill('synthetic fixture')
      await page.locator('#auth-password').press('Enter')
    }
    const releaseTitle = (title: string) => page.locator('strong[title]').and(page.getByText(title, { exact: true }))
    await expect(releaseTitle('First English title')).toBeVisible()
    await expect(page.getByText('Deezer', { exact: true })).toHaveCount(0)
    const trigger = page.getByRole('button', { name: scenario.locale === 'ru'
      ? `Действия для «${artistId}»`
      : `More actions for ${artistId}` })
    const edit = scenario.locale === 'ru' ? 'Редактировать релизы' : 'Edit releases'
    const visibility = scenario.locale === 'ru' ? 'Видимость релизов' : 'Release visibility'
    const menu = page.getByRole('menu')
    await expect(page.getByRole('button', { name: edit, exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: visibility, exact: true })).toHaveCount(0)
    const editItem = menu.getByRole('menuitem', { name: edit, exact: true })
    const done = page.getByRole('button', { name: scenario.locale === 'ru' ? 'Готово' : 'Done editing', exact: true })
    const chooseEdit = async () => {
      await trigger.click()
      await expect(menu.getByRole('menuitem', { name: visibility, exact: true })).toHaveCount(0)
      await editItem.click()
    }
    if (scenario.role !== 'admin') {
      const popular = (id: number) => page.locator(`[data-discovery-track="${id}"]`)
      await page.locator('#artist-popular-tab').click()
      await expect(popular(1001)).toBeVisible()
      await expect(popular(1002)).toBeVisible()
      await expect(popular(1003)).toHaveCount(0)
      await expect(popular(1004)).toHaveCount(0)
      await page.locator('#artist-discography-tab').click()
      await expect(releaseTitle('Второе название')).toBeVisible()
      await chooseEdit()
      await expect(page.locator('[data-release-edit]')).toHaveCount(0)
      await expect(page.getByText('Deezer', { exact: true })).toBeVisible()
      await expect(page.getByText('Monochrome', { exact: true })).toBeVisible()
      const releaseArea = scenario.input === 'guest' ? page.locator('[data-release-group="artistGuestReleases"]') : page
      const hide = releaseArea.getByRole('button', { name: 'Hide Второе название' })
      const show = releaseArea.getByRole('button', { name: 'Show Второе название' })
      await expect(hide).toHaveCSS('color', 'rgb(113, 226, 161)')
      await hide.click()
      await expect(popular(1002)).toHaveCount(0)
      await expect(popular(1001)).toHaveCount(1)
      await expect(releaseTitle('Второе название')).toBeVisible()
      await expect(show).toHaveCSS('color', 'rgb(255, 155, 155)')
      await expect(show).toBeFocused()
      await page.screenshot({ path: info.outputPath('release-eye-actions.png'), animations: 'disabled' })
      await done.click()
      await expect(trigger).toBeFocused()
      await expect(releaseTitle('Второе название')).toHaveCount(0)
      await expect(releaseTitle('First English title')).toBeVisible()
      await page.locator('#artist-popular-tab').click()
      await expect(popular(1001)).toBeVisible()
      await expect(popular(1002)).toHaveCount(0)
      if (scenario.input === 'orphan') await page.evaluate(() => sessionStorage.setItem('fixture.offline', '1'))
      await page.reload()
      await expect(releaseTitle('First English title')).toBeVisible()
      await expect(page.getByText('Hidden releases (1)', { exact: true })).toHaveCount(0)
      await expect(releaseTitle('Второе название')).toHaveCount(0)
      await chooseEdit()
      await show.click()
      await expect(show).toHaveCount(0)
      if (scenario.input === 'orphan') await expect(popular(1002)).toHaveCount(0)
      else await expect(popular(1002)).toHaveCount(1)
      if (scenario.input !== 'orphan') await expect(hide).toBeFocused()
      await page.keyboard.press('Escape')
      await expect(done).toBeVisible()
      await done.click()
      await expect(trigger).toBeFocused()
      if (scenario.input === 'orphan') await expect(releaseTitle('Второе название')).toHaveCount(0)
      else await expect(releaseTitle('Второе название')).toBeVisible()
      expect(requests).toEqual([])
      expect(visibilityWrites).toEqual([{ release_id: 'mc-a-55', hidden: true }, { release_id: 'ne-a-7', hidden: false }])
      return
    }
    if (scenario.input === 'keyboard') await trigger.press('ArrowDown')
    else await trigger.click()
    await expect(menu.getByRole('menuitem', { name: visibility, exact: true })).toHaveCount(0)
    await expect(editItem).toBeVisible()
    await page.screenshot({ path: info.outputPath('artist-release-actions.png'), animations: 'disabled' })
    if (scenario.input === 'keyboard') {
      for (let step = 0; step < await menu.getByRole('menuitem').count() && !await editItem.evaluate(el => el === document.activeElement); step++) {
        await page.keyboard.press('ArrowDown')
      }
      await expect(editItem).toBeFocused()
      await page.keyboard.press('Enter')
    } else {
      await editItem.click()
    }
    await expect(menu).toHaveCount(0)
    await expect(done).toBeFocused()
    const from = page.locator('[data-release-edit="3214"]')
    const to = page.locator('[data-release-edit="mc-a-55"]')
    await expect(from).toHaveAttribute('draggable', 'true')
    await expect(from.getByText('Deezer', { exact: true })).toBeVisible()
    await expect(to.getByText('Monochrome', { exact: true })).toBeVisible()
    if (scenario.input === 'keyboard') await expect(from).toHaveCSS('animation-name', 'none')
    else await expect(from).toHaveCSS('animation-duration', '0.43s')
    await expect(page.getByRole('button', { name: scenario.locale === 'ru' ? 'Скрыть First English title' : 'Hide First English title' })).toBeVisible()
    await page.screenshot({ path: info.outputPath('release-edit-grid.png'), animations: 'disabled' })
    const dialog = page.getByRole('dialog')
    const review = async () => {
      if (scenario.input === 'drag') await from.dragTo(to, { sourcePosition: { x: 40, y: 40 }, targetPosition: { x: 40, y: 40 } })
      else {
        await from.focus()
        await from.press('Enter')
        await expect(from).toHaveAttribute('aria-pressed', 'true')
        await to.focus()
        await to.press('Space')
      }
      await expect(dialog).toBeVisible()
      const target = dialog.getByRole('radio', { name: /Второе название/ })
      if (scenario.blocked) await expect(target).not.toBeChecked()
      else await expect(target).toBeChecked()
      if (scenario.blocked !== 'unavailable') {
        await expect(dialog.getByText(/2025-02-01.*Deezer/)).toBeVisible()
        await expect(dialog.getByText(/2025-02-02.*Monochrome/)).toBeVisible()
      }
    }
    await review()
    await page.screenshot({ path: info.outputPath('release-merge-review.png'), animations: 'disabled' })
    if (scenario.blocked) {
      const edition = scenario.blocked === 'edition'
      const selected = edition ? 'Второе название' : 'First English title'
      const rejected = edition ? 'First English title' : 'Второе название'
      if (scenario.blocked === 'unavailable') {
        await expect(dialog.getByRole('alert')).toContainText('These releases could not be verified.')
        await expect(dialog.getByText('Fleeting Lullaby')).toHaveCount(0)
        await expect(dialog.getByRole('button', { name: 'Check again' })).toBeVisible()
      } else {
        await expect(dialog.getByRole('status')).toContainText(edition
          ? 'Не удалось подтвердить, что это одно и то же издание.' : 'Track durations differ.')
        await expect(dialog.getByText('Fleeting Lullaby')).toBeVisible()
        await expect(dialog.getByText('Deezer: 2:53')).toBeVisible()
        await expect(dialog.getByText('Monochrome: 3:13')).toBeVisible()
      }
      expect(visibilityWrites).toEqual([])
      const keep = dialog.getByRole('button', { name: edition ? 'Оставить выбранную версию' : 'Keep selected version' })
      await expect(keep).toBeDisabled()
      await dialog.getByRole('radio', { name: new RegExp(selected) }).check()
      await page.screenshot({ path: info.outputPath('release-personal-choice.png'), animations: 'disabled' })
      await keep.click()
      if (edition) {
        await expect(dialog.getByRole('alert')).toContainText('Не удалось полностью сохранить выбор.')
        await keep.click()
      }
      await expect(dialog).toHaveCount(0)
      await expect(done).toBeVisible()
      await done.click()
      await expect(releaseTitle(selected)).toBeVisible()
      await expect(releaseTitle(rejected)).toHaveCount(0)
      expect(requests.map(request => request.operation)).toEqual(['preview'])
      expect(visibilityWrites).toEqual(!edition ? [{ release_id: 'mc-a-55', hidden: true }] : [
        { release_id: 'ne-a-7', hidden: false }, { release_id: '3214', hidden: true }, { release_id: '3214', hidden: true },
      ])
      await page.reload()
      await expect(releaseTitle(selected)).toBeVisible()
      await expect(releaseTitle(rejected)).toHaveCount(0)
      return
    }
    await dialog.getByRole('button', { name: scenario.locale === 'ru' ? 'Отмена' : 'Cancel' }).click()
    await expect(dialog).toHaveCount(0)
    expect(requests.map(request => request.operation)).toEqual(['preview'])
    await expect(from).toBeVisible()
    await expect(to).toBeVisible()
    await review()
    await dialog.getByRole('radio', { name: /First English title/ }).check()
    await dialog.getByRole('button', { name: scenario.locale === 'ru' ? 'Объединить релизы' : 'Merge releases' }).click()
    await expect(dialog).toHaveCount(0)
    await expect(done).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(done).toBeVisible()
    await done.click()
    await expect(done).toHaveCount(0)
    await expect(releaseTitle('First English title')).toHaveCount(1)
    await expect(releaseTitle('Второе название')).toHaveCount(0)
    await expect(page.getByText(scenario.locale === 'ru' ? 'Релизы объединены.' : 'Releases merged.', { exact: true })).toHaveCount(0)
    expect(requests.map(request => request.operation)).toEqual(['preview', 'preview', 'confirm'])
    expect(requests[2]).toMatchObject({ artist_id: artistId, release_ids: fixture.released, retained_title_release_id: '3214', expected_revision: 0, preview_fingerprint: 'fixture-revision' })
  })
}
