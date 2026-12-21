import { expect, test } from '@playwright/test'

for (const { locale, theme } of [{ locale: 'en', theme: 'dark' }, { locale: 'ru', theme: 'light' }] as const) {
  test(`switches the same lyrics selection in sidebar and fullscreen (${locale}, ${theme})`, async ({ page }, info) => {
    const title = 'Fixture Signal'
    const recording = {
      id: '98aa7563-af80-46c9-b3c1-8c72dd31bb30', title,
      artists: [{ id: '09ae7563-af80-46c9-b3c1-8c72dd31bb30', name: 'Fixture Artist' }],
      duration_ms: 12_000, version_kind: 'original',
    }
    const user = { id: 'b6f128db-af80-46c9-b3c1-8c72dd31bb30', username: 'Listener', role: 'user', status: 'active', version: 1 }
    await page.setViewportSize({ width: 1000, height: 720 })
    let requests = 0
    await page.exposeFunction('lyricsRequest', () => { requests++ })
    await page.addInitScript(({ locale, theme, recording, user }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', theme)
      Reflect.set(window, 'isTauri', true)
      const snapshot = { title: recording.title, state: 'paused', duration_ms: 12_000, position_ms: 1500, volume: 0.6, can_seek: true }
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(command: string) {
          if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (command === 'auth_connect') return user
          if (command === 'catalog_page') return { items: [{ kind: 'recording', recording }], next_cursor: null }
          if (command === 'player_recording') return recording
          if (command === 'audio_open' || command === 'audio_control') return snapshot
          if (command === 'playlist_page') return { items: [], next_cursor: null }
          if (command === 'followed_artists') return []
          if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (command === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          if (command === 'lyrics_resolve') {
            await Reflect.get(window, 'lyricsRequest')()
            const line = { format: 'lrc', offset_ms: 0, lines: [{ timestamp_ms: 0, text: 'Fixture first line' }] }
            const plain = { format: 'plain', offset_ms: 0, lines: [{ text: 'Fixture alternate line' }] }
            const automatic = `lrclib:${'a'.repeat(64)}`
            return { text: line, error: null, cached: true, automatic_id: automatic, variants: [
              { text: line, id: automatic, source: 'lrclib', language: 'en', sync: 'line', cached: true },
              { text: plain, id: `lrc_red:${'b'.repeat(64)}`, source: 'lrc_red', language: 'ja', sync: 'plain', cached: false },
            ] }
          }
          return null
        },
      })
    }, { locale, theme, recording, user })

    const more = locale === 'ru' ? `Действия для «${title}»` : `More actions for ${title}`
    const enqueue = locale === 'ru' ? `Добавить «${title}» в очередь` : `Add ${title} to queue`
    const openAudio = locale === 'ru' ? `Открыть локальный файл для «${title}»` : `Open local file for ${title}`
    const picker = locale === 'ru' ? 'Версия текста' : 'Lyrics version'
    const auto = locale === 'ru' ? 'Автоматически' : 'Automatic'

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
    await expect(sidebar.getByText('Fixture first line')).toBeVisible()
    await sidebar.getByRole('combobox', { name: picker }).click()
    await page.getByRole('option', { name: /^lrc\.red/ }).click()
    await expect(sidebar.getByText('Fixture alternate line')).toBeVisible()
    await page.screenshot({ path: info.outputPath('lyrics-sidebar.png'), animations: 'disabled' })

    await page.locator('#player-artwork').click()
    const fullscreen = page.locator('#fullscreen-player[open]')
    await expect(fullscreen.getByText('Fixture alternate line')).toBeVisible()
    await fullscreen.getByRole('combobox', { name: picker }).click()
    const choices = fullscreen.getByRole('listbox', { name: picker })
    await expect(choices).toBeVisible()
    await expect(choices.getByRole('option', { name: auto, exact: true })).toBeVisible()
    await expect(choices.getByRole('option', { name: /^lrc\.red/ })).toHaveText(
      locale === 'ru' ? 'lrc.red · японский · Без синхронизации' : 'lrc.red · Japanese · Plain text',
    )
    await page.screenshot({ path: info.outputPath('lyrics-fullscreen-picker.png'), animations: 'disabled' })
    await fullscreen.getByRole('combobox', { name: picker }).press('Home')
    await fullscreen.getByRole('combobox', { name: picker }).press('Enter')
    await expect(fullscreen.getByText('Fixture first line')).toBeVisible()
    await fullscreen.locator('#close-fullscreen-player').click()
    await expect(sidebar.getByText('Fixture first line')).toBeVisible()
    expect(requests).toBe(1)
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
  })
}
