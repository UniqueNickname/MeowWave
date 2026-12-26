import { expect, test } from '@playwright/test'

for (const { theme, width, online } of [
  { theme: 'dark', width: 1360, online: false },
  { theme: 'light', width: 750, online: false },
  { theme: 'dark', width: 1866, online: true },
]) {
  test(`opens a fixed station without replenishing (${theme}, ${online ? 'online' : 'offline'})`, async ({ page }, info) => {
    // The full online journey also verifies 50 rows, screenshots, playlist
    // save/delete and a second station. Keep each assertion's timeout intact.
    if (online) test.setTimeout(30_000)
    const operations: string[] = []
    await page.exposeFunction('fixedRadioOperation', (operation: string) => operations.push(operation))
    await page.addInitScript(({ theme, online }) => {
      localStorage.setItem('meowwave.theme', theme)
      const artistId = '00000000-0000-4000-8000-000000000010'
      const stationId = '00000000-0000-4000-8000-000000000020'
      const seed = { id: artistId, name: 'Fixture Artist' }
      const station = {
        id: stationId, seed_kind: 'artist', seed_id: artistId, title: 'Fixture Station',
        source: 'user', updated_at: '2026-12-18T06:00:00Z', offline_playable: true,
      }
      const savedPlaylist = {
        id: '00000000-0000-4000-8000-000000000050', title: 'Fixture Station', revision: 51, item_count: 50,
      }
      let saved = false
      let deleteAttempts = 0
      const titles = ['First synthetic track', 'Second synthetic track', ...(online ? Array.from({ length: 48 }, (_, i) => `Synthetic track ${i + 3}`) : [])]
      const tracks = titles.map((title, position) => ({
        kind: 'recording',
        id: `00000000-0000-4000-8000-00000001${String(position).padStart(4, '0')}`,
        title,
        artists: [seed],
        duration_ms: 120_000,
        revision: 1,
      }))
      let current: typeof tracks[number] | undefined
      const audio = () => ({
        generation: 1, title: current?.title ?? null, track_id: current?.id, state: current ? 'playing' : 'idle',
        position_ms: 0, duration_ms: current?.duration_ms ?? null, can_seek: Boolean(current), volume: 0.5,
      })
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (name === 'followed_artists') return []
          if (name === 'catalog_page') return { items: [], next_cursor: null }
          if (name === 'playlist_page') {
            if (saved) await Reflect.get(window, 'fixedRadioOperation')('stale_playlist_page')
            return { items: [], next_cursor: null, cached: saved }
          }
          if (name === 'playlist_items' && saved && args?.playlistId === savedPlaylist.id) {
            return {
              playlist: savedPlaylist, cached: false, next_cursor: null,
              items: tracks.map((recording, position) => ({ id: recording.id, recording, recording_id: recording.id, position })),
            }
          }
          if (name === 'playlist_delete') {
            await Reflect.get(window, 'fixedRadioOperation')(`delete:${args?.playlistId}:${args?.baseVersion}:${args?.operationId}`)
            if (++deleteAttempts === 1) throw new Error('SYNC_STORAGE_UNAVAILABLE')
            saved = false
            return null
          }
          if (name === 'download_inventory_snapshot') {
            if (args?.recordingIds) await Reflect.get(window, 'fixedRadioOperation')('presence_batch')
            return {
              revision: 'fixture', preview_total: 1,
              items: [{ recording_id: tracks[0]?.id, title: tracks[0]?.title, duration_ms: 120_000, size_bytes: 4_000 }],
            }
          }
          if (name === 'catalog_metadata') return Object.fromEntries(tracks
            .filter(track => (args?.recordingIds as string[] | undefined)?.includes(track.id))
            .map(track => [track.id, { ...track, like: { active: false, pending: false, conflict: false } }]))
          if (name === 'catalog_artwork' && online && args?.id !== tracks[1]?.id && args?.id !== tracks[47]?.id) {
            const canvas = document.createElement('canvas')
            canvas.width = canvas.height = 128
            const context = canvas.getContext('2d')!
            const index = tracks.findIndex(track => track.id === args?.id)
            context.fillStyle = ['#275a7d', '#9d4d67', '#a68a48', '#49766a'][Math.max(0, index) % 4]!
            context.fillRect(0, 0, 128, 128)
            return canvas.toDataURL()
          }
          if (name === 'discovery_artwork') {
            await Reflect.get(window, 'fixedRadioOperation')(`cover:${args?.url}`)
            return 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7'
          }
          if (name === 'download_queue') return []
          if (name === 'download_start') {
            await Reflect.get(window, 'fixedRadioOperation')(`download:${args?.recordingId}`)
            return null
          }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'audio_open_catalog_source' || name === 'audio_prefetch_catalog_source' || name === 'audio_open_managed' || name === 'audio_open') {
            await Reflect.get(window, 'fixedRadioOperation')(name)
          }
          if (name === 'player_recording') return tracks.find(track => track.id === args?.recordingId) ?? null
          if (name === 'audio_open_catalog_source' || name === 'audio_open_managed' || name === 'audio_open') {
            current = tracks.find(track => track.id === args?.recordingId)
            return audio()
          }
          if (name === 'audio_control') return audio()
          if (name === 'recommendations' || name === 'recommendation_cached') {
            const action = args?.action as { operation?: string }
            if (action.operation) await Reflect.get(window, 'fixedRadioOperation')(action.operation)
            if (action.operation === 'radios') return { items: [station, { ...station, id: '00000000-0000-4000-8000-000000000021', seed_id: '00000000-0000-4000-8000-000000000011', title: 'Other station' }], has_more: false, cached: !online }
            if (action.operation === 'start') return {
              id: 'fixture-stream', station_id: stationId, revision: 1, snapshot_revision: 4,
              target_size: 50, snapshot_updated_at: '2026-12-18T06:00:00Z', state: online ? 'ready' : 'partial', cached: !online,
              items: tracks.map((recording, position) => ({
                position, recording, recording_id: recording.id, provider_source_ids: [], scoring_source: { kind: 'metadata' },
                ...(position === 1 && online ? {
                  release: { id: artistId, title: 'Album fixture', discovery_artwork: 'https://cdn-images.dzcdn.net/images/cover/fixture/100x100.jpg' },
                } : {}),
                ...(position === 47 && online ? {
                  display: { album_title: 'Late cover fixture', artwork_url: 'https://cdn-images.dzcdn.net/images/cover/later/100x100.jpg' },
                } : {}),
              })),
            }
            if (action.operation === 'save_radio') {
              saved = true
              return savedPlaylist
            }
            return { items: [], has_more: false }
          }
          return null
        },
      })
    }, { theme, online })

    await page.setViewportSize({ width, height: width === 1866 ? 900 : 1000 })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    await expect(page.locator('#auth-password')).toHaveCount(0)
    if (width === 1866) {
      const expand = page.getByRole('button', { name: 'Expand your library' })
      if (await expand.isVisible()) await expand.click()
    }
    await page.evaluate(() => { location.hash = '/radio' })
    const card = page.locator('[data-radio-station-card]').getByRole('button', { name: /^Fixture Station/ })
    await expect(card).toBeVisible()
    if (width === 1866) {
      await expect(page.locator('#radio-play-latest')).toContainText('Fixture Station')
      const header = page.locator('[data-collection-header]')
      await expect.poll(async () => Math.round((await header.boundingBox())!.height)).toBe(228)
      await expect.poll(async () => Math.round((await page.locator('[data-radio-stations]').boundingBox())!.y)).toBe(348)
      await page.screenshot({ path: info.outputPath('radio-stations-desktop.png'), animations: 'disabled' })
    }
    await card.click()
    await expect(page.locator('#radio-page').getByRole('heading', { name: 'Station tracks' })).toBeVisible()
    await expect(page.locator('#radio-page').getByText('Second synthetic track')).toBeVisible()
    await expect(page.locator('#radio-page').getByText(/Updated/)).toHaveCount(0)
    await expect.poll(() => operations.filter(operation => operation === 'presence_batch').length).toBe(1)
    if (online) {
      await expect(page.locator('#radio-page').getByRole('button', { name: 'Like Second synthetic track' })).toBeEnabled()
      await expect(page.locator('#radio-page li').nth(1).locator('img')).toBeVisible()
    }
    if (width === 1866) {
      const cascade = page.locator('[data-collection-header] [data-artwork-cascade="header"]')
      await expect.poll(async () => {
        const box = (await cascade.boundingBox())!
        return Object.fromEntries(Object.entries(box).map(([name, value]) => [name, Math.round(value)]))
      }).toEqual({ x: 328, y: 122, width: 312, height: 184 })
      await expect.poll(async () => Math.round((await page.locator('#radio-page').boundingBox())!.y)).toBe(348)
      await expect(page.locator('#radio-all-stations')).toBeVisible()
      await expect.poll(async () => Math.round((await page.locator('#radio-page [data-track-row]').first().boundingBox())!.y)).toBe(410)
    }
    await page.screenshot({ path: info.outputPath(`fixed-radio-${theme}-${online ? 'online' : 'offline'}.png`), animations: 'disabled' })
    if (online) {
      const rows = page.locator('#radio-page li')
      await expect(rows).toHaveCount(50)
      await rows.nth(47).scrollIntoViewIfNeeded()
      await expect(rows.nth(47).locator('img')).toBeVisible()
      expect(operations).toContain('cover:https://cdn-images.dzcdn.net/images/cover/later/100x100.jpg')
      await page.screenshot({ path: info.outputPath('fixed-radio-late-cover.png') })
      await page.getByRole('button', { name: 'Download Fixture Station' }).click()
      const downloads = () => operations.filter(operation => operation.startsWith('download:'))
      await expect.poll(() => downloads()[0]).toBe('download:00000000-0000-4000-8000-000000010001')
      expect(downloads()).not.toContain('download:00000000-0000-4000-8000-000000010000')
      const save = page.getByRole('button', { name: 'Save as playlist' })
      await expect(save.locator('svg.lucide-save')).toBeVisible()
      await save.click()
      await expect.poll(() => operations.includes('save_radio')).toBe(true)
      await expect.poll(() => operations.includes('stale_playlist_page')).toBe(true)
      const sidebarPlaylist = page.locator('#media-library [title="Fixture Station"]')
      await expect(sidebarPlaylist).toBeVisible()
      await page.evaluate(() => { location.hash = '/' })
      await expect(page.getByRole('main').getByRole('button', { name: 'Fixture Station Tracks 50', exact: true })).toBeVisible()
      await page.evaluate(() => { location.hash = '/library/playlists' })
      await expect(page.getByRole('main').getByRole('button', { name: 'Fixture Station Tracks 50', exact: true })).toBeVisible()
      await page.screenshot({ path: info.outputPath('fixed-radio-saved-playlist-library.png') })
      await sidebarPlaylist.click()
      await page.locator('#playlist-options').click()
      await page.locator('#playlist-delete').click()
      const confirm = page.locator('#playlist-delete-form button[type=submit]')
      await confirm.click()
      await expect(page.getByRole('alert').filter({ hasText: 'Could not delete the playlist.' })).toBeVisible()
      await expect(confirm).toBeEnabled()
      await confirm.click()
      await expect(page.locator('#playlist-options')).toHaveCount(0)
      await expect(page.getByRole('button', { name: 'Fixture Station', exact: true })).toHaveCount(0)
      const attempts = operations.filter(operation => operation.startsWith('delete:'))
      expect(attempts).toHaveLength(2)
      expect(attempts[0]).toMatch(/^delete:00000000-0000-4000-8000-000000000050:51:[0-9a-f-]{36}$/)
      expect(attempts[1]).toBe(attempts[0])
    } else {
      await expect(page.locator('#radio-page').getByText(/Offline: 1 of 2/)).toBeVisible()
      await expect(page.locator('#radio-page').getByRole('button', { name: 'Play Second synthetic track' })).toBeDisabled()
      expect(operations).not.toContain('audio_open_catalog_source')
      await expect(page.getByRole('button', { name: 'Download Fixture Station' })).toBeDisabled()
      await expect(page.getByRole('button', { name: 'Save as playlist' })).toHaveCount(0)
    }
    expect(operations.filter(operation => operation === 'start')).toHaveLength(1)
    expect(operations).not.toContain('next')
    expect(operations).not.toContain('audio_prefetch_catalog_source')
    const opens = () => operations.filter(operation => operation.startsWith('audio_open')).length
    expect(opens()).toBe(0)
    if (!online) {
      await page.locator('#radio-page').getByRole('button', { name: 'Play First synthetic track' }).click()
      await expect.poll(() => operations.includes('audio_open_managed')).toBe(true)
      expect(operations).not.toContain('audio_open_catalog_source')
      expect(operations.filter(operation => operation.startsWith('download:'))).toHaveLength(0)
    } else {
      // Explicit Play uses the previewed list without another station request.
      await page.evaluate(() => { location.hash = '/recommendations/radio' })
      await page.locator('[data-radio-station-card]').getByRole('button', { name: /^Fixture Station/ }).click()
      await page.getByRole('button', { name: 'Play in order', exact: true }).click()
      await expect.poll(opens).toBeGreaterThan(0)
      expect(operations.filter(operation => operation === 'start')).toHaveLength(2)
      const alreadyOpened = opens()
      await page.locator('#radio-all-stations').click()
      await page.locator('[data-radio-station-card]').getByRole('button', { name: /^Other station/ }).click()
      await expect(page.locator('#radio-page').getByText('Second synthetic track')).toBeVisible()
      expect(opens()).toBe(alreadyOpened)
      await page.goBack()
      expect(opens()).toBe(alreadyOpened)
    }
  })
}
