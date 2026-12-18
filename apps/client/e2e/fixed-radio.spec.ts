import { expect, test } from '@playwright/test'

for (const { theme, width } of [{ theme: 'dark', width: 1360 }, { theme: 'light', width: 750 }]) {
  test(`opens a cached fixed station without replenishing its queue (${theme})`, async ({ page }, info) => {
    const operations: string[] = []
    await page.exposeFunction('fixedRadioOperation', (operation: string) => operations.push(operation))
    await page.addInitScript((theme) => {
      localStorage.setItem('meowwave.theme', theme)
      const artistId = '00000000-0000-4000-8000-000000000010'
      const stationId = '00000000-0000-4000-8000-000000000020'
      const seed = { id: artistId, name: 'Fixture Artist' }
      const station = {
        id: stationId, seed_kind: 'artist', seed_id: artistId, title: 'Fixture Station',
        source: 'user', updated_at: '2026-12-18T06:00:00Z', offline_playable: true,
      }
      const tracks = ['First synthetic track', 'Second synthetic track'].map((title, position) => ({
        kind: 'recording',
        id: `00000000-0000-4000-8000-00000000003${position}`,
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
          if (name === 'playlist_page' || name === 'catalog_page') return { items: [], next_cursor: null }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          if (name === 'download_queue') return []
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'audio_open_catalog_source' || name === 'audio_prefetch_catalog_source') {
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
            if (action.operation === 'radios') return { items: [station], has_more: false, cached: true }
            if (action.operation === 'start') return {
              id: 'fixture-stream', station_id: stationId, revision: 1, snapshot_revision: 4,
              target_size: 50, state: 'partial', cached: true,
              items: tracks.map((recording, position) => ({
                position, recording, recording_id: recording.id, provider_source_ids: [], scoring_source: { kind: 'metadata' },
              })),
            }
            return { items: [], has_more: false }
          }
          return null
        },
      })
    }, theme)

    await page.setViewportSize({ width, height: 1000 })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    await expect(page.locator('#auth-password')).toHaveCount(0)
    await page.evaluate(() => { location.hash = '/radio' })
    await page.getByRole('button', { name: /Fixture Station/ }).first().click()
    await expect(page.locator('#radio-page').getByRole('heading', { name: 'Up next' })).toBeVisible()
    await expect(page.locator('#radio-page').getByText('Second synthetic track')).toBeVisible()
    expect(operations.filter(operation => operation === 'start')).toHaveLength(1)
    expect(operations).not.toContain('next')
    expect(operations).not.toContain('audio_open_catalog_source')
    expect(operations).not.toContain('audio_prefetch_catalog_source')
    await page.screenshot({ path: info.outputPath(`fixed-radio-${theme}.png`) })
  })
}
