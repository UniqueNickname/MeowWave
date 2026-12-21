import { expect, test } from '@playwright/test'

for (const { locale, theme, single, editable } of [
  { locale: 'en', theme: 'dark', single: false, editable: true },
  { locale: 'ru', theme: 'light', single: false, editable: true },
  { locale: 'en', theme: 'light', single: true, editable: false },
  { locale: 'en', theme: 'light', single: true, editable: true },
] as const) {
  test(`lyrics sidebar gear and editor (${locale}, ${theme}, single=${single}, editable=${editable})`, async ({ page }, info) => {
    test.setTimeout(30_000)
    const title = 'Fixture Signal'
    const recording = {
      id: '98aa7563-af80-46c9-b3c1-8c72dd31bb30', title,
      artists: [{ id: '09ae7563-af80-46c9-b3c1-8c72dd31bb30', name: 'Fixture Artist' }],
      duration_ms: 12_000, version_kind: 'original',
    }
    const user = { id: 'b6f128db-af80-46c9-b3c1-8c72dd31bb30', username: 'Listener', role: 'user', status: 'active', version: 1 }
    await page.setViewportSize({ width: locale === 'ru' ? 780 : 1000, height: 720 })
    await page.emulateMedia({ reducedMotion: locale === 'ru' ? 'reduce' : 'no-preference' })
    let requests = 0
    const seekPositions: number[] = []
    const alignmentActions: string[] = []
    const editActions: [string, string][] = []
    await page.exposeFunction('editFixture', (action: string, variant: string) => editActions.push([action, variant]))
    await page.exposeFunction('alignmentFixture', (action: string) => alignmentActions.push(action))
    await page.exposeFunction('seekFixture', (position: number) => { seekPositions.push(position) })
    await page.exposeFunction('lyricsRequest', () => { requests++ })
    await page.addInitScript(({ locale, theme, recording, user, single, editable }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', theme)
      Reflect.set(window, 'isTauri', true)
      const snapshot = { title: recording.title, state: 'paused', duration_ms: 12_000, position_ms: 1500, volume: 0.6, can_seek: true }
      let alignmentStarted = false
      let revision = 0
      let offset = 0
      let edited: string[] | undefined
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(command: string, args?: { action?: { kind: string; position_ms?: number }; request?: { action: string; variant_id?: string; expected_revision?: number; delta_ms?: number; lines?: string[] } }) {
          if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (command === 'auth_connect') return user
          if (command === 'catalog_page') return { items: [{ kind: 'recording', recording }], next_cursor: null }
          if (command === 'player_recording') return recording
          if (command === 'audio_control' && args?.action?.kind === 'seek' && args.action.position_ms !== undefined) {
            snapshot.position_ms = args.action.position_ms
            await Reflect.get(window, 'seekFixture')(snapshot.position_ms)
          }
          if (command === 'audio_open' || command === 'audio_control') return snapshot
          if (command === 'playlist_page') return { items: [], next_cursor: null }
          if (command === 'followed_artists') return []
          if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (command === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          if (command === 'lyrics_edit') {
            const request = args?.request
            if (!editable || !request?.variant_id?.startsWith('lrclib:')) return { eligible: false, revision: 0, offset_ms: 0, locked: false }
            await Reflect.get(window, 'editFixture')(request.action, request.variant_id)
            if (request.action !== 'status') {
              if (request.expected_revision !== revision) throw new Error('REVISION_CONFLICT')
              revision++
              if (request.action === 'shift') offset += request.delta_ms!
              if (request.action === 'reset' || request.action === 'rollback') offset = 0
              if (request.action === 'save') edited = request.lines
              if (request.action === 'rollback') edited = undefined
            }
            return { eligible: true, revision, offset_ms: offset, locked: !!edited, lines: edited, sync: 'local' }
          }
          if (command === 'lyrics_alignment') {
            const action = args?.request?.action
            await Reflect.get(window, 'alignmentFixture')(action)
            if (single) return { available: true, configured: true, error: 'AUDIO_UNAVAILABLE' }
            if (locale === 'ru') return { available: true, configured: false, error: 'MODEL_UNAVAILABLE' }
            if (action === 'enqueue') {
              alignmentStarted = true
              return { available: true, configured: true, state: 'queued' }
            }
            if (!alignmentStarted) return { available: true, configured: true }
            return { available: true, configured: true, state: 'completed', coverage: 0.92, confidence: 0.89, candidate: {
              id: `local_alignment:${'c'.repeat(64)}`, source: 'local_alignment', cached: true, sync: 'line', language: 'en',
              text: { format: 'lrc', offset_ms: 0, lines: [{ timestamp_ms: 1100, text: 'Locally aligned fixture' }] },
            } }
          }
          if (command === 'lyrics_resolve') {
            await Reflect.get(window, 'lyricsRequest')()
            const line = { format: 'lrc', offset_ms: 200, lines: [{ timestamp_ms: 1000, text: 'Fixture first line' }] }
            const presentation = { rows: { 0: { end_ms: 3000, words: [
              { start_ms: 1000, end_ms: 1550, from: 0, to: 7 },
              { start_ms: 1800, end_ms: 2200, from: 8, to: 13, reading: 'reading' },
              { start_ms: 2200, end_ms: 2900, from: 14, to: 18 },
            ], annotations: [{ kind: 'translation', language: 'ja', text: 'Synthetic translation' }], sections: ['Synthetic section'] } } }
            const plain = { format: 'plain', offset_ms: 0, lines: [{ text: 'Fixture alternate line' }] }
            const automatic = `lrclib:${'a'.repeat(64)}`
            return { text: line, error: null, cached: true, automatic_id: automatic, variants: [
              { text: line, presentation, id: automatic, source: 'lrclib', language: 'en', sync: 'word', cached: true },
              ...(single ? [] : [{ text: plain, id: `lrc_red:${'b'.repeat(64)}`, source: 'lrc_red', language: 'ja', sync: 'plain', cached: false }]),
            ] }
          }
          return null
        },
      })
    }, { locale, theme, recording, user, single, editable })

    const more = locale === 'ru' ? `Действия для «${title}»` : `More actions for ${title}`
    const enqueue = locale === 'ru' ? `Добавить «${title}» в очередь` : `Add ${title} to queue`
    const openAudio = locale === 'ru' ? `Открыть локальный файл для «${title}»` : `Open local file for ${title}`
    const settings = locale === 'ru' ? 'Настройки текста' : 'Lyrics settings'
    const auto = locale === 'ru' ? 'Автоматически' : 'Automatic'
    const alignment = locale === 'ru' ? 'Синхронизировать текст' : 'Create synced lyrics'
    const openEditor = locale === 'ru' ? 'Редактировать текст' : 'Edit text'
    const saveEditor = locale === 'ru' ? 'Сохранить правки' : 'Save edits'
    const restore = locale === 'ru' ? 'Восстановить оригинал' : 'Restore original'
    const restoreConfirm = locale === 'ru' ? 'Восстановить текст и сбросить смещение' : 'Restore original and reset timing'

    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('fixture password')
    await page.locator('#auth-password').press('Enter')
    await page.locator('#open-library').click()
    await page.locator('main').getByRole('button', { name: more, exact: true }).first().click()
    await page.getByRole('menuitem', { name: enqueue, exact: true }).click()
    await page.locator('#playback-panel').getByRole('button', { name: more, exact: true }).click()
    await page.getByRole('menuitem', { name: openAudio, exact: true }).click()
    await page.locator('#toggle-lyrics').click()
    const sidebar = page.locator('#lyrics-panel')
    await expect(sidebar.locator('[data-lyric-word="active"]')).toHaveText('Fixture')
    const gear = sidebar.getByRole('button', { name: settings, exact: true })
    const close = sidebar.getByRole('button', { name: locale === 'ru' ? 'Закрыть текст песни' : 'Close lyrics', exact: true })
    await expect(close).toBeVisible()
    if (!single || editable) {
      const gearBox = (await gear.boundingBox())!
      const closeBox = (await close.boundingBox())!
      expect(Math.abs(gearBox.y + gearBox.height / 2 - (closeBox.y + closeBox.height / 2))).toBeLessThanOrEqual(1)
      expect(gearBox.x + gearBox.width).toBeLessThanOrEqual(closeBox.x)
      await gear.focus()
      await page.keyboard.press('Tab')
      await expect(close).toBeFocused()
    }
    const choices = page.getByRole('menu', { name: settings, exact: true })
    const editor = page.getByRole('dialog', { name: openEditor, exact: true })
    if (single) {
      await expect.poll(() => alignmentActions).toContain('status')
      await expect(sidebar.getByText(alignment, { exact: true })).toHaveCount(0)
      if (!editable) {
        await expect(gear).toHaveCount(0)
        await close.click()
        await expect(sidebar).toHaveCount(0)
        return
      }
      await gear.click()
      await expect(choices.getByRole('menuitemradio')).toHaveCount(0)
      await choices.getByRole('menuitem', { name: openEditor, exact: true }).click()
      await expect(editor.getByRole('textbox')).toBeFocused()
      await page.keyboard.press('Escape')
      await expect(editor).toHaveCount(0)
      await expect(gear).toBeFocused()
      return
    }
    await expect(gear.locator('svg.lucide-settings')).toBeVisible()
    await expect(gear).toHaveText('')
    await expect(sidebar.getByText('Synthetic translation')).toBeVisible()
    await expect(sidebar.getByRole('heading', { name: 'Synthetic section' })).toBeVisible()
    expect(await sidebar.locator('[data-lyric-start="1800"] ruby rt').textContent()).toBe('reading')
    await expect(sidebar.getByText(/Правки текста на этом ПК|Lyrics edits on this PC/)).toHaveCount(0)
    await sidebar.locator('#lyrics-timing-earlier').click()
    await sidebar.locator('[data-lyric-start="1800"]').click()
    await expect.poll(() => seekPositions.at(-1)).toBe(1900)
    await expect(sidebar.locator('[data-lyric-word="active"]')).toContainText('first')
    await page.screenshot({ path: info.outputPath('lyrics-sidebar-words.png'), animations: 'disabled' })
    await gear.click()
    await expect(choices.getByRole('menuitemradio', { name: auto, exact: true })).toHaveAttribute('aria-checked', 'true')
    const alternate = choices.getByRole('menuitemradio', { name: /^lrc\.red/ })
    await expect(alternate).toHaveText(locale === 'ru' ? 'lrc.red · японский · Без синхронизации' : 'lrc.red · Japanese · Plain text')
    await alternate.click()
    await expect(sidebar.getByText('Fixture alternate line')).toBeVisible()
    await page.screenshot({ path: info.outputPath('lyrics-sidebar.png'), animations: 'disabled' })

    await page.locator('#player-artwork').click()
    const fullscreen = page.locator('#fullscreen-player[open]')
    await expect(fullscreen.getByText('Fixture alternate line')).toBeVisible()
    await expect(fullscreen.getByRole('button', { name: settings, exact: true })).toHaveCount(0)
    await expect(fullscreen.getByText(alignment, { exact: true })).toHaveCount(0)
    await expect(fullscreen.getByRole('link', { name: 'lrc.red' })).toBeVisible()
    await fullscreen.locator('#close-fullscreen-player').click()
    await gear.press('ArrowDown')
    await expect(choices).toBeVisible()
    await page.keyboard.press('Home')
    await page.keyboard.press('Enter')
    await expect(gear).toBeFocused()
    await page.locator('#player-artwork').click()
    await expect(fullscreen.locator('[data-lyric-start="1000"]')).toBeVisible()
    await expect(fullscreen.locator('#lyrics-timing-reset')).toContainText('+100')
    await fullscreen.locator('#lyrics-timing-reset').click()
    await expect(fullscreen.locator('[data-lyric-word="active"]')).toHaveCount(0)
    await fullscreen.locator('li[aria-current="true"] button').press('Enter')
    await expect.poll(() => seekPositions.at(-1)).toBe(1200)
    await expect(fullscreen.locator('[data-lyric-word="active"]')).toHaveText('Fixture')
    await fullscreen.locator('#lyrics-panel div[class*="_scroll_"][tabindex="0"]').first().focus()
    await fullscreen.locator('#lyrics-panel div[class*="_scroll_"][tabindex="0"]').first().press('PageDown')
    await expect(fullscreen.getByRole('button', { name: locale === 'ru' ? 'Возобновить автопрокрутку' : 'Resume following lyrics' })).toBeVisible()
    await page.screenshot({ path: info.outputPath('lyrics-fullscreen-words.png'), animations: 'disabled' })
    await fullscreen.locator('#close-fullscreen-player').click()
    await expect(sidebar.getByRole('button', { name: locale === 'ru' ? 'Возобновить автопрокрутку' : 'Resume following lyrics' })).toHaveCount(0)
    await expect(sidebar.locator('[data-lyric-word="active"]')).toHaveText('Fixture')
    expect(requests).toBe(1)
    await gear.click()
    await choices.getByRole('menuitem', { name: openEditor, exact: true }).click()
    await editor.getByRole('textbox').fill('Synthetic edited line')
    await page.screenshot({ path: info.outputPath('lyrics-editor.png'), animations: 'disabled' })
    await editor.getByRole('button', { name: saveEditor }).click()
    await expect(editor).toHaveCount(0)
    await expect(sidebar.getByText('Synthetic edited line', { exact: true })).toBeVisible()
    await expect(sidebar.locator('[data-lyric-start]')).toHaveCount(0)
    await gear.click()
    await choices.getByRole('menuitem', { name: restore, exact: true }).click()
    const restoreDialog = page.getByRole('dialog', { name: restore, exact: true })
    await restoreDialog.getByRole('button', { name: restoreConfirm }).click()
    await expect(restoreDialog).toHaveCount(0)
    await expect(sidebar.locator('[data-lyric-start="1000"]')).toBeVisible()
    expect(editActions.filter(([action]) => action !== 'status').map(([action]) => action)).toEqual(['shift', 'reset', 'save', 'rollback'])
    expect(editActions.every(([, variant]) => variant.startsWith('lrclib:'))).toBe(true)
    if (locale === 'ru') {
      await expect.poll(() => alignmentActions).toContain('status')
      await expect(sidebar.getByText(alignment, { exact: true })).toHaveCount(0)
      await expect(sidebar.getByRole('button', { name: 'Начать синхронизацию' })).toHaveCount(0)
      await gear.click()
      await expect(choices.getByRole('menuitem', { name: alignment, exact: true })).toHaveCount(0)
      await page.keyboard.press('Escape')
      expect(alignmentActions).not.toContain('enqueue')
    } else {
      await expect(sidebar.getByText(alignment, { exact: true })).toHaveCount(0)
      await gear.click()
      await choices.getByRole('menuitem', { name: alignment, exact: true }).click()
      const alignmentDialog = page.getByRole('dialog', { name: alignment, exact: true })
      await expect(alignmentDialog.getByText(/The original lyrics stay unchanged/)).toHaveCount(0)
      await alignmentDialog.getByRole('button', { name: 'Start alignment' }).click()
      await expect(alignmentDialog.getByText('Waiting to align lyrics.')).toBeVisible()
      await expect(alignmentDialog.getByText('Word coverage: 92%. Match estimate: 89%.')).toBeVisible()
      await page.keyboard.press('Escape')
      await expect(alignmentDialog).toHaveCount(0)
      await expect(gear).toBeFocused()
      expect(alignmentActions.filter(action => action === 'enqueue')).toHaveLength(1)
      await gear.click()
      await expect(choices.getByRole('menuitemradio', { name: auto, exact: true })).toHaveAttribute('aria-checked', 'true')
      await choices.getByRole('menuitemradio', { name: /^Local alignment/ }).click()
      await expect(sidebar.getByText('Locally aligned fixture')).toBeVisible()
      await page.locator('#player-artwork').click()
      await expect(fullscreen.getByText('Locally aligned fixture')).toBeVisible()
      await fullscreen.locator('#close-fullscreen-player').click()
      await expect(sidebar.getByText(alignment, { exact: true })).toHaveCount(0)
    }
    await page.screenshot({ path: info.outputPath('lyrics-local-alignment.png'), animations: 'disabled' })
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
  })
}
