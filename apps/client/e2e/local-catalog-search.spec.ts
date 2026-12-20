import { expect, test } from '@playwright/test'

test('online metadata starts while the local catalog loads; audio search starts only on demand', async ({ page }) => {
  const calls: string[] = []
  const recording = {
    id: '24056e49-0a2a-46a8-9302-6af96144cc30',
    title: 'Кот 東京',
    duration_ms: 93000,
    version_kind: 'unknown',
    artists: [{ id: '24056e49-0a2a-46a8-9302-6af96144cc31', name: 'Fixture Artist' }],
    like: { active: true, pending: false, conflict: false },
  }
  const netease = { id: 'ne-t-3398330215', title: 'NetEase fixture track', duration_ms: 187533, artist: { id: 'ne-b-200', name: 'NetEase fixture artist', artwork: null }, album: null }
  const seed = { entity: 'recording', external_id: 'AAAAAAAAAAAAAAAAAAAAA1', title: 'Café 東京', artist: 'Example', album: 'Example album', duration_ms: 94000 }
  const profile = { id: 'b6f128db-af80-46c9-b3c1-8c72dd31bb30', username: 'Listener', role: 'user', status: 'active', version: 1 }
  let releaseRead: () => void
  const snapshotAllowed = new Promise<void>((resolve) => { releaseRead = resolve })
  await page.exposeFunction('localSearchCall', (name: string) => { calls.push(name) })
  await page.exposeFunction('localSearchWait', () => snapshotAllowed)
  await page.addInitScript(({ profile, recording, seed, netease }) => {
    localStorage.setItem('meowwave.theme', 'light')
    let resolveAttempts = 0
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(command: string, args?: Record<string, unknown>) {
        if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
        if (command === 'auth_connect') return profile
        if (command === 'playlist_page') return { items: [], next_cursor: null }
        if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (command === 'followed_artists' || command === 'download_queue') return []
        if (command === 'music_source_settings') {
          return { policy: { playback: { netease: { enabled: true, priority: 0 }, bandcamp: { enabled: false, priority: 1 }, soundcloud: { enabled: false, priority: 2 }, hitmos_fm: { enabled: false, priority: 3 }, youtube: { enabled: false, priority: 4 } } } }
        }
        if (command === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
        if (command === 'catalog_page') {
          const view = args?.view as { kind: string; query?: string; seed?: boolean }
          if (view.kind !== 'search') return { items: [], next_cursor: null }
          const items = [{ kind: 'recording', recording }]
          if (args?.localOnly) return { items, next_cursor: null, cached: true }
          if (view.seed) await Reflect.get(window, 'localSearchWait')()
          return { items: [...items, { kind: 'catalog_only', entry: seed }], next_cursor: null, cached: false, snapshot_status: 'ready' }
        }
        if (command === 'metadata_search' || command === 'catalog_discovery' || command === 'resolve_local_recording' || command === 'search_music') {
          await Reflect.get(window, 'localSearchCall')(command === 'search_music' ? `search_music:${args?.provider}` : command)
          if (command === 'catalog_discovery') return { artists: [], albums: [], tracks: [netease], partial: false, next_offset: null }
          if (command === 'search_music') return []
          if (command === 'resolve_local_recording') {
            if (++resolveAttempts === 1) throw new Error('SYNC_CONFLICT')
            return { ...recording, id: '24056e49-0a2a-46a8-9302-6af96144cc32', title: seed.title, like: { ...recording.like, active: false } }
          }
          return { data: { recordings: [] }, stale: false }
        }
        return null
      },
    })
  }, { profile, recording, seed, netease })
  await page.setViewportSize({ width: 1040, height: 700 })
  await page.goto('/')
  await page.locator('#auth-username').fill('Listener')
  await page.locator('#auth-password').fill('synthetic fixture')
  await page.locator('#auth-password').press('Enter')
  await page.locator('#catalog-query').fill('東京')
  await page.locator('#catalog-query').press('Enter')
  await expect.poll(() => calls.includes('catalog_discovery') && calls.includes('metadata_search')).toBe(true)
  await expect(page.locator('[data-track-list-skeleton]')).toBeVisible()
  for (const title of [recording.title, seed.title, netease.title]) {
    await expect(page.getByText(title, { exact: true })).toHaveCount(0)
  }
  expect(calls.some(call => call.startsWith('search_music:'))).toBe(false)
  await expect(page.getByRole('button', { name: 'Also search online' })).toHaveCount(0)

  releaseRead!()
  const row = page.locator('[data-catalog-seed-track]')
  await expect(page.locator('[data-track-list-skeleton]')).toHaveCount(0)
  await expect(row.getByText(seed.title, { exact: true })).toBeVisible()
  await expect(page.getByText(recording.title, { exact: true })).toBeVisible()
  await expect(page.getByText(netease.title, { exact: true })).toBeVisible()
  expect(calls.some(call => call.startsWith('search_music:'))).toBe(false)

  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light')
  await page.screenshot({ path: test.info().outputPath('catalog-search-light.png') })
  await expect(row).toBeVisible()
  await row.getByRole('button', { name: 'Download: Café 東京' }).click()
  await expect.poll(() => calls.filter(call => call === 'resolve_local_recording').length).toBe(1)
  await expect(page.getByText('This result could match more than one recording.')).toBeVisible()
  await expect(row).toBeVisible()
  await row.getByRole('button', { name: 'Download: Café 東京' }).click()
  await expect.poll(() => calls.filter(call => call === 'resolve_local_recording').length).toBe(2)
  await expect(row).toHaveCount(0)
  await expect(page.getByText(seed.title, { exact: true })).toBeVisible()

  await page.getByRole('button', { name: 'Search audio files' }).click()
  await expect.poll(() => calls.filter(call => call.startsWith('search_music:'))).toEqual(['search_music:netease'])
  await page.getByRole('button', { name: 'Search results' }).click()
  await expect(page.getByText(netease.title, { exact: true })).toBeVisible()

  await page.context().setOffline(true)
  await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false)
  const callsBeforeOffline = calls.length
  await page.locator('#catalog-query').fill('Кот')
  await page.locator('#catalog-query').press('Enter')
  await expect(page.getByText(recording.title, { exact: true })).toBeVisible()
  await expect(page.getByText('Showing the local copy.')).toHaveCount(0)
  await expect(row).toHaveCount(0)
  expect(calls).toHaveLength(callsBeforeOffline)
})

test('a fast failure must not show a retry while discovery is still loading', async ({ page }) => {
  let releaseDiscovery!: () => void
  const discoveryAllowed = new Promise<void>((resolve) => { releaseDiscovery = resolve })
  await page.exposeFunction('awaitDelayedSearch', () => discoveryAllowed)
  await page.addInitScript(() => {
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(command: string) {
        if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
        if (command === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
        if (command === 'playlist_page' || command === 'catalog_page') return { items: [], next_cursor: null }
        if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (command === 'followed_artists' || command === 'download_queue') return []
        if (command === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
        if (command === 'metadata_search') {
          Reflect.set(window, 'metadataSearchFailed', true)
          throw new Error('SERVICE_UNAVAILABLE')
        }
        if (command === 'catalog_discovery') {
          await Reflect.get(window, 'awaitDelayedSearch')()
          return {
            tracks: [], albums: [], next_offset: null, partial: true,
            artists: [{ id: '555', name: 'Delayed provider artist', artwork: null }],
          }
        }
        return null
      },
    })
  })
  await page.goto('/')
  await page.locator('#auth-username').fill('Listener')
  await page.locator('#auth-password').fill('synthetic fixture')
  await page.locator('#auth-password').press('Enter')
  await page.locator('#catalog-query').fill('Persona 5')
  await page.locator('#catalog-query').press('Enter')

  const results = page.getByRole('region', { name: 'Search results' })
  await page.waitForFunction(() => Reflect.get(window, 'metadataSearchFailed') === true)
  await expect(results).toHaveAttribute('aria-busy', 'true')
  await expect(results.locator('[data-track-list-skeleton]')).toBeVisible()
  await expect(results.getByRole('button', { name: 'Retry', exact: true })).toHaveCount(0)
  await expect(results.getByRole('button', { name: /Delayed provider artist/ })).toHaveCount(0)

  releaseDiscovery()
  await expect(results.getByRole('button', { name: /Delayed provider artist/ })).toBeVisible()
  await expect(results).toHaveAttribute('aria-busy', 'false')
  await expect(results.locator('[data-track-list-skeleton]')).toHaveCount(0)
  await expect(results.getByRole('button', { name: 'Retry', exact: true })).toBeVisible()
})
