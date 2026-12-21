import { expect, test } from '@playwright/test'

const artistId = '321305ac-7f31-4e9a-895b-50b2af271288'
const fixture = {
  released: ['3214', 'mc-a-55'],
  cover: 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jqlsAAAAASUVORK5CYII=',
}

for (const scenario of [
  { theme: 'dark', locale: 'en', width: 1120, role: 'admin', input: 'drag' },
  { theme: 'light', locale: 'ru', width: 530, role: 'admin', input: 'keyboard' },
  { theme: 'dark', locale: 'en', width: 1120, role: 'user', input: 'none' },
] as const) {
  test(`merges only after review of artist releases (${scenario.input})`, async ({ page }, info) => {
    test.setTimeout(35_000)
    await page.setViewportSize({ width: scenario.width, height: 1050 })
    await page.emulateMedia({ reducedMotion: scenario.locale === 'ru' ? 'reduce' : 'no-preference' })
    const requests: Record<string, unknown>[] = []
    let personalHidden = false
    const visibilityWrites: { release_id: string; hidden: boolean }[] = []
    await page.exposeFunction('personalVisibility', (change?: { release_id: string; hidden: boolean }) => {
      if (change) {
        visibilityWrites.push(change)
        personalHidden = change.hidden
      }
      return personalHidden
    })
    await page.exposeFunction('recordMergeRequest', (request: Record<string, unknown>) => { requests.push(request) })
    await page.addInitScript(({ theme, locale, role, artistId, fixture }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      const user = { status: 'active', username: 'Listener', id: 'fixture', role, version: 1 }
      const artist = { id: artistId, name: 'Fixture Artist', artwork: null }
      const first = { id: fixture.released[0], artist, title: 'First English title', artwork: fixture.cover, release_type: 'album', release_date: '2025-02-01' }
      const other = { id: fixture.released[1], artist, title: 'Второе название', artwork: fixture.cover, release_type: 'single', release_date: '2025-02-02' }
      const empty = { artists: [artist], albums: [], tracks: [], partial: false, next_offset: null }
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
            albums: merged ? [{ ...first, title: merged }] : [first, other],
            manual_release_merge_ids: merged ? { [first.id!]: first.id } : { [first.id!]: first.id, [other.id!]: other.id },
          }
          if (name === 'artist_release_visibility') {
            const hidden = await Reflect.get(window, 'personalVisibility')(args?.change)
            return {
              release_visibility_ids: { [first.id!]: first.id, [other.id!]: other.id, 'ne-a-7': other.id },
              hidden_releases: hidden ? [{ release_id: 'ne-a-7', title: other.title, release_type: other.release_type, release_date: other.release_date }] : [],
            }
          }
          if (name === 'catalog_release_equivalence') {
            const request = args?.request as { operation: string; release_ids: string[]; retained_title_release_id?: string }
            await Reflect.get(window, 'recordMergeRequest')(request)
            if (request.operation === 'preview') {
              return {
                release_ids: request.release_ids, revision: 0, preview_fingerprint: 'fixture-revision',
                options: [first, other].map((release, index) => ({
                  release_id: release.id, title: release.title, release_type: release.release_type,
                  release_date: release.release_date, artwork: release.artwork, provider: index ? 'monochrome' : 'deezer',
                })),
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
    await expect(page.getByText('First English title', { exact: true })).toBeVisible()
    const trigger = page.getByRole('button', { name: scenario.locale === 'ru'
      ? `Действия для «${artistId}»`
      : `More actions for ${artistId}` })
    const edit = scenario.locale === 'ru' ? 'Редактировать релизы' : 'Edit releases'
    const visibility = scenario.locale === 'ru' ? 'Видимость релизов' : 'Release visibility'
    const menu = page.getByRole('menu')
    await expect(page.getByRole('button', { name: edit, exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: visibility, exact: true })).toHaveCount(0)
    const chooseVisibility = async () => {
      await trigger.click()
      await menu.getByRole('menuitem', { name: visibility, exact: true }).click()
    }
    if (scenario.role !== 'admin') {
      await trigger.click()
      await expect(menu.getByRole('menuitem', { name: edit, exact: true })).toHaveCount(0)
      await page.keyboard.press('Escape')
      await expect(page.getByText('Второе название', { exact: true })).toBeVisible()
      expect(requests).toEqual([])
      await chooseVisibility()
      await page.getByRole('button', { name: 'Hide Второе название' }).click()
      await expect(page.getByRole('status').getByText('Hidden: Второе название')).toBeVisible()
      await page.getByRole('button', { name: 'Done' }).click()
      await expect(page.getByText('Второе название', { exact: true })).toHaveCount(0)
      await expect(page.getByText('First English title', { exact: true })).toBeVisible()
      await page.reload()
      await expect(page.getByText('Hidden releases (1)')).toBeVisible()
      await expect(page.getByText('Второе название', { exact: true })).toHaveCount(0)
      await chooseVisibility()
      await page.getByText('Hidden releases (1)', { exact: true }).click()
      await page.getByRole('button', { name: 'Restore Второе название' }).click()
      await expect(page.getByRole('status').getByText('Restored: Второе название')).toBeVisible()
      await page.getByRole('button', { name: 'Done' }).click()
      await expect(page.getByText('Второе название', { exact: true })).toBeVisible()
      expect(visibilityWrites).toEqual([{ release_id: 'mc-a-55', hidden: true }, { release_id: 'ne-a-7', hidden: false }])
      return
    }
    if (scenario.input === 'keyboard') await trigger.press('ArrowDown')
    else await trigger.click()
    await expect(menu.getByRole('menuitem', { name: visibility, exact: true })).toBeVisible()
    const editItem = menu.getByRole('menuitem', { name: edit, exact: true })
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
    await expect(page.getByRole('button', { name: scenario.locale === 'ru' ? 'Готово' : 'Done editing', exact: true })).toBeFocused()
    const from = page.locator('[data-release-edit="3214"]')
    const to = page.locator('[data-release-edit="mc-a-55"]')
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
      await expect(dialog.getByRole('radio', { name: /Второе название/ })).toBeChecked()
      await expect(dialog.getByText(/2025-02-01.*Deezer/)).toBeVisible()
      await expect(dialog.getByText(/2025-02-02.*Monochrome/)).toBeVisible()
    }
    await review()
    await page.screenshot({ path: info.outputPath('release-merge-review.png'), animations: 'disabled' })
    await dialog.getByRole('button', { name: scenario.locale === 'ru' ? 'Отмена' : 'Cancel' }).click()
    await expect(dialog).toHaveCount(0)
    expect(requests.map(request => request.operation)).toEqual(['preview'])
    await expect(from).toBeVisible()
    await expect(to).toBeVisible()
    await review()
    await dialog.getByRole('radio', { name: /First English title/ }).check()
    await dialog.getByRole('button', { name: scenario.locale === 'ru' ? 'Объединить релизы' : 'Merge releases' }).click()
    await expect(dialog).toHaveCount(0)
    await expect(page.getByText('First English title', { exact: true })).toHaveCount(1)
    await expect(page.getByText('Второе название', { exact: true })).toHaveCount(0)
    expect(requests.map(request => request.operation)).toEqual(['preview', 'preview', 'confirm'])
    expect(requests[2]).toMatchObject({ artist_id: artistId, release_ids: fixture.released, retained_title_release_id: '3214', expected_revision: 0, preview_fingerprint: 'fixture-revision' })
  })
}
