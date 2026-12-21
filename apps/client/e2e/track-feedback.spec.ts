import { expect, test } from '@playwright/test'

const artistId = '321305ac-7f31-4e9a-895b-50b2af271288'
const recordingId = '00000000-0000-4000-8000-000000000061'
const playlistId = '00000000-0000-4000-8000-000000000012'
const discoveryId = 'mc-t-899'
const title = 'Fixture Song - Slowed Down'

for (const scenario of [
  { discovery: true, theme: 'dark', locale: 'en', width: 1360, offline: false },
  { discovery: false, theme: 'light', locale: 'ru', width: 520, offline: false },
  { discovery: true, theme: 'light', locale: 'en', width: 520, offline: true },
]) {
  test(`common track menu saves and undoes exact feedback (${scenario.discovery ? 'discovery' : 'catalog'}, ${scenario.offline ? 'offline' : scenario.theme})`, async ({ page }, info) => {
    const operations: Array<{ id: string; discovery: boolean; active: boolean | null }> = []
    const imported: string[] = []
    let active = false
    let linked = !scenario.discovery
    await page.exposeFunction('fixtureTrackFeedback', (change: { id: string; discovery: boolean; active: boolean | null }) => {
      operations.push(change)
      if (scenario.offline) throw new Error('SERVER_UNREACHABLE')
      if (change.active !== null) {
        if (!linked) throw new Error('TRACK_NOT_FOUND')
        active = change.active
      }
      return { active, recording_id: linked ? recordingId : null }
    })
    await page.exposeFunction('fixtureTrackImport', (id: string) => {
      imported.push(id)
      linked = true
    })
    const unwanted: string[] = []
    await page.exposeFunction('fixtureUnwantedAudio', (name: string) => { unwanted.push(name) })
    await page.addInitScript(({ artistId, recordingId, playlistId, discoveryId, title, scenario }) => {
      localStorage.setItem('meowwave.theme', scenario.theme)
      localStorage.setItem('meowwave.locale', scenario.locale)
      const artist = { id: artistId, name: 'Fixture Artist', artwork: null }
      const sourceArtist = { ...artist, id: 'mc-b-100' }
      const album = { id: 'mc-a-198', title: 'Fixture Album', artist: sourceArtist, release_type: 'single' }
      const discovery = { id: discoveryId, title, artist: sourceArtist, duration_ms: 182000, album }
      const recording = { id: recordingId, title, artists: [artist], duration_ms: 182000, version_kind: 'original' }
      const playlist = { id: playlistId, title: 'Fixture Playlist', revision: 1, item_count: 1 }
      const account = { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return account
          if (name === 'followed_artists') return [artist]
          if (name === 'playlist_page') return { items: [playlist], next_cursor: null, cached: false }
          if (name === 'playlist_items') return {
            playlist, next_cursor: null, cached: false,
            items: [{ id: recordingId, recording, position: 0, added_at: 1730422800000 }],
          }
          if (name === 'catalog_artist_profile') return artist
          if (name === 'catalog_page') return { items: [], next_cursor: null, cached: false }
          if (name === 'artist_release_visibility') return { hidden_releases: [], release_visibility_ids: { [album.id]: album.id } }
          if (name === 'catalog_discovery') return { artists: [artist], albums: [album], tracks: [discovery], partial: false, next_offset: null }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          if (name === 'download_queue' || name === 'saved_albums') return []
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'discovery_track_states') return {}
          if (name === 'discovery_import_recording') {
            await Reflect.get(window, 'fixtureTrackImport')(args?.providerId)
            return recording
          }
          if (name === 'recommendations') {
            const action = args?.action as { operation: string; id: string; discovery: boolean; active?: boolean } | undefined
            if (action?.operation === 'recording_feedback') {
              return Reflect.get(window, 'fixtureTrackFeedback')({ ...action, active: action.active ?? null })
            }
          }
          if (['search_music', 'check_music_source', 'publish_external_recording', 'set_recording_like'].includes(name)) {
            await Reflect.get(window, 'fixtureUnwantedAudio')(name)
          }
          return null
        },
        transformCallback() { return 0 },
      })
    }, { artistId, recordingId, playlistId, discoveryId, title, scenario })
    await page.setViewportSize({ width: scenario.width, height: 900 })
    await page.goto(scenario.discovery ? `/#/artist/${artistId}` : `/#/playlist/${playlistId}`)
    const login = page.locator('#auth-username')
    if (await login.isVisible()) {
      await login.fill('Listener')
      await page.locator('#auth-password').fill('synthetic fixture')
      await page.locator('#auth-password').press('Enter')
    }
    const open = page.getByRole('button', { name: scenario.locale === 'ru'
      ? `Действия для «${title}»` : `More actions for ${title}` })
    await open.click()
    const dialog = page.getByRole('dialog')
    if (scenario.offline) {
      const retry = dialog.getByRole('menuitem', { name: 'Couldn’t check track feedback. Try again.' })
      await expect(retry).toBeVisible()
      await retry.click()
      await expect(page.getByText('Couldn’t check track feedback. Nothing changed.')).toBeVisible()
      expect(operations.every(action => action.active === null)).toBe(true)
      expect(imported).toEqual([])
      await page.screenshot({ path: info.outputPath('track-feedback-offline.png') })
      return
    }
    const reduce = dialog.getByRole('menuitem', { name: scenario.locale === 'ru'
      ? 'Реже рекомендовать этот трек' : 'Recommend this track less often' })
    const undo = dialog.getByRole('menuitem', { name: scenario.locale === 'ru'
      ? 'Отменить «Реже рекомендовать»' : 'Undo recommending this track less often' })
    await expect(reduce).toBeEnabled()
    expect(imported).toEqual([])
    expect(operations.every(action => action.active === null)).toBe(true)
    await page.screenshot({ path: info.outputPath('track-feedback-ready.png') })
    await reduce.click()
    await expect(undo).toBeEnabled()
    expect(imported).toEqual(scenario.discovery ? [discoveryId] : [])
    await page.keyboard.press('Escape')
    await expect(dialog).not.toBeVisible()
    await open.click()
    await expect(undo).toBeEnabled()
    await page.screenshot({ path: info.outputPath('track-feedback-active.png') })
    await undo.click()
    await expect(reduce).toBeEnabled()
    expect(operations.filter(action => action.active !== null).map(action => ({
      id: action.id, discovery: action.discovery, active: action.active,
    }))).toEqual([true, false].map(active => ({
      id: scenario.discovery ? discoveryId : recordingId, discovery: scenario.discovery, active,
    })))
    expect(unwanted).toEqual([])
  })
}
