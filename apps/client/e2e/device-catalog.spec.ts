import { expect, test } from '@playwright/test'

test('switches the device snapshot and browses without server reads or unresolved actions', async ({ page }, info) => {
  const rejected: string[] = []
  await page.exposeFunction('externalCall', (name: string) => rejected.push(name))
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.theme', 'dark')
    const ready = {
      state: 'ready', path: 'D:\\Caches\\MeowWave\\Catalog\\offline-snapshot.sqlite',
      bytes: 4 * 2 ** 30, version: 1, generation: 'a'.repeat(64), can_restore: false,
    }
    const disabled = { state: 'disabled', path: null, bytes: null, version: null, generation: null, can_restore: true }
    let status: typeof ready | typeof disabled = disabled
    let attempts = 0
    const artist = { entity: 'artist', external_id: 'AAAAAAAAAAAAAAAAAAAAA1', title: 'Offline Artist', artist: null, album: null, duration_ms: null }
    const album = { entity: 'release', external_id: 'BBBBBBBBBBBBBBBBBBBBB1', title: 'Offline Release', artist: null, album: null, duration_ms: null }
    const track = { entity: 'recording', external_id: 'CCCCCCCCCCCCCCCCCCCCC1', title: 'Offline Track', artist: artist.title, album: album.title, duration_ms: 60000 }
    const wrap = (entry: object) => ({ kind: 'catalog_only', entry })
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, unknown>) {
        if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
        if (name === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
        if (name === 'device_catalog_status') return status
        if (name === 'device_catalog_change') {
          if (args?.change === 'choose' && attempts++ > 0) throw new Error('CATALOG_SNAPSHOT_INCOMPATIBLE')
          status = args?.change === 'disconnect' ? disabled : ready
          return status
        }
        if (['catalog_discovery', 'metadata_search', 'resolve_local_recording', 'audio_open_catalog'].includes(name)) {
          await Reflect.get(window, 'externalCall')(name)
          throw new Error('SERVER_UNREACHABLE')
        }
        if (name === 'playlist_page') return { items: [], next_cursor: null }
        if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
        if (name === 'followed_artists' || name === 'download_queue') return []
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (name === 'catalog_page') {
          const view = args?.view as { kind: string; scope?: string }
          if (view.kind !== 'local_entity' && view.kind !== 'search') return { items: [], next_cursor: null, cached: true }
          if (!args?.localOnly) {
            await Reflect.get(window, 'externalCall')(name)
            throw new Error('SERVER_UNREACHABLE')
          }
          const base = { cached: true, device_snapshot: true, snapshot_status: 'ready', next_cursor: null }
          if (view.kind === 'search') return { ...base, items: [wrap(artist)] }
          if (view.scope === 'artist') return {
            ...base, catalog_entity: artist, items: args?.cursor ? [wrap(track)] : [wrap(album)],
            next_cursor: args?.cursor ? null : 'device-catalog:fixture:10:-',
          }
          return { ...base, catalog_entity: album, items: [wrap(track)] }
        }
        return null
      },
    })
  })

  await page.setViewportSize({ width: 940, height: 800 })
  await page.goto('/')
  await page.locator('#auth-username').fill('Listener')
  await page.locator('#auth-password').fill('synthetic fixture')
  await page.locator('#auth-password').press('Enter')
  await page.locator('#open-settings').click()
  await page.locator('#open-general-settings').click()
  const panel = page.getByRole('region', { name: 'Offline catalog' })
  await expect(panel.getByText('No snapshot connected')).toBeVisible()
  await panel.getByRole('button', { name: 'Choose snapshot' }).click()
  await expect(panel.getByText('Connected', { exact: true })).toBeVisible()
  await expect(panel.getByText(/4 GB/)).toBeVisible()
  await panel.screenshot({ path: info.outputPath('device-catalog-dark.png') })
  await panel.getByRole('button', { name: 'Choose snapshot' }).click()
  await expect(panel.getByRole('alert')).toContainText('not supported')
  await expect(panel.getByText(/offline-snapshot.sqlite/)).toBeVisible()
  await panel.getByRole('button', { name: 'Disconnect' }).click()
  await expect(panel.getByText('No snapshot connected')).toBeVisible()
  await panel.getByRole('button', { name: 'Restore previous snapshot' }).click()
  await expect(panel.getByText('Connected', { exact: true })).toBeVisible()
  await page.evaluate(() => { document.documentElement.dataset.theme = 'light' })
  await panel.screenshot({ path: info.outputPath('device-catalog-light.png') })

  await page.context().setOffline(true)
  await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false)
  await page.locator('#catalog-query').fill('Offline Artist')
  await page.locator('#catalog-query').press('Enter')
  await page.getByRole('button', { name: 'Offline Artist …AAAAAAA1 · Local catalog', exact: true }).click()
  await page.locator('#catalog-more').click()
  await expect(page.getByText('Offline Track', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Offline Release', exact: true }).click()
  await expect(page.locator('#workspace-heading')).toHaveText('Offline Release')
  await expect(page.getByText(/only saved audio/)).toBeVisible()
  await expect(page.getByRole('button', { name: 'Like Offline Track' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Enable track actions via server' })).toHaveCount(0)
  expect(rejected).toEqual([])

  // A previously opened Deezer profile is not a Spotify identity. With the
  // server down its exact snapshot alternatives remain selectable locally.
  await page.evaluate(() => { location.hash = '/discovery/artist/123?title=Offline%20Artist' })
  await expect(page.getByRole('heading', { name: 'Artists in the local catalog' })).toBeVisible()
  await page.getByRole('button', { name: 'Offline Artist …AAAAAAA1 · Local catalog', exact: true }).click()
  await expect(page).toHaveURL(/catalog\/local\/artist\/AAAAAAAAAAAAAAAAAAAAA1/)
  await expect(page.getByRole('button', { name: 'Offline Release', exact: true })).toBeVisible()
})
