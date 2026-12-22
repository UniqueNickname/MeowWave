import { expect, test } from '@playwright/test'

test('track menu closes and radio shows progress before metadata or the station is ready', async ({ page }, info) => {
  let resolveSeed!: () => void
  let resolveStation!: () => void
  const seed = new Promise<void>((resolve) => { resolveSeed = resolve })
  const station = new Promise<void>((resolve) => { resolveStation = resolve })
  const reads: string[] = []
  await page.exposeFunction('radioLaunchWaitForSeed', () => seed)
  await page.exposeFunction('radioLaunchWaitForStation', () => station)
  await page.exposeFunction('radioLaunchRead', (name: string) => { reads.push(name) })

  await page.addInitScript(() => {
    const artist = { id: '123', name: 'Fixture Artist', release_count: 1 }
    const saved = { ...artist, id: 'fixture-artist', discovery_id: artist.id }
    const discovery = { id: '899', title: 'Fixture song', artist, duration_ms: 182000 }
    const recording = { id: '00000000-0000-4000-8000-000000000061', title: discovery.title, artists: [saved], version_kind: 'master', duration_ms: discovery.duration_ms }
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, unknown>) {
        if (['search_music', 'check_music_source', 'discovery_import_recording'].includes(name)) {
          await Reflect.get(window, 'radioLaunchRead')(name)
        }
        if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
        if (name === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
        if (name === 'followed_artists') return [saved]
        if (name === 'catalog_page' || name === 'playlist_page') return { items: [], next_cursor: null, cached: false }
        if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
        if (name === 'download_queue') return []
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (name === 'discovery_track_states') return {}
        if (name === 'catalog_discovery') {
          return { artists: [artist], albums: [], tracks: [discovery], partial: false, next_offset: null }
        }
        if (name === 'discovery_import_recording') {
          await Reflect.get(window, 'radioLaunchWaitForSeed')()
          return recording
        }
        if (name === 'recommendations' && (args?.action as { operation?: string } | undefined)?.operation === 'start') {
          await Reflect.get(window, 'radioLaunchRead')('station')
          await Reflect.get(window, 'radioLaunchWaitForStation')()
          return {
            id: 'fixture-stream',
            station_id: '00000000-0000-4000-8000-000000000062', revision: 1, snapshot_revision: 1,
            state: 'partial', target_size: 50, items: [{ position: 0, recording_id: recording.id, recording, provider_source_ids: [], scoring_source: { kind: 'metadata' } }],
          }
        }
        return null
      },
    })
  })
  await page.setViewportSize({ width: 1360, height: 900 })
  await page.goto('/')
  await page.locator('#auth-username').fill('Listener')
  await page.locator('#auth-password').fill('synthetic fixture')
  await page.locator('#auth-password').press('Enter')
  await page.getByRole('button', { name: 'Fixture Artist', exact: true }).click()
  await page.locator('#artist-popular-tab').click()
  await page.locator('[data-discovery-track]').getByRole('button', { name: 'More actions for Fixture song' }).click()
  await page.getByRole('menuitem', { name: 'Open radio' }).click()
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await expect(page.locator('#radio-page').getByText('Loading station tracks…')).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Fixture song' })).toBeVisible()
  await expect.poll(() => reads).toEqual(['discovery_import_recording'])
  await page.screenshot({ path: info.outputPath('radio-preparing.png') })
  resolveSeed()
  await expect.poll(() => reads).toEqual(['discovery_import_recording', 'station'])
  await expect(page).toHaveURL(/#\/radio\/recording\/00000000-0000-4000-8000-000000000061/)
  await expect(page.locator('#radio-page').getByText('Loading station tracks…')).toBeVisible()
  resolveStation()
  await expect(page.locator('#radio-page').getByText('Fixture song')).toBeVisible()
})
