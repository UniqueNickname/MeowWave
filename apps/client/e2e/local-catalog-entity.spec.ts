import { expect, test } from '@playwright/test'

test('local catalog entity pages preserve editions, unknown positions and cached navigation', async ({ page }) => {
  const calls: { command: string; args?: Record<string, unknown> }[] = []
  await page.exposeFunction('recordCatalogCall', (command: string, args?: Record<string, unknown>) => {
    calls.push({ command, args })
  })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.theme', 'dark')
    const artist = { entity: 'artist', external_id: 'AAAAAAAAAAAAAAAAAAAAA1', title: 'Fixture Artist', artist: null, album: null, duration_ms: null }
    const homonym = { ...artist, external_id: 'AAAAAAAAAAAAAAAAAAAAA2' }
    const album = { entity: 'release', external_id: 'BBBBBBBBBBBBBBBBBBBBB1', title: 'Same Edition', year: 2020, artist: null, album: null, duration_ms: null }
    const other = { ...album, external_id: 'BBBBBBBBBBBBBBBBBBBBB2', year: undefined }
    const track = { entity: 'recording', external_id: 'CCCCCCCCCCCCCCCCCCCCC1', title: 'Fixture Track', artist: artist.title, artist_ref: artist.external_id, album: album.title, album_ref: album.external_id, duration_ms: 90000, year: 2020 }
    const foreign = { ...track, title: 'Unrelated release track', external_id: 'CCCCCCCCCCCCCCCCCCCCC3', artist_ref: homonym.external_id }
    const nextTrack = { ...track, external_id: 'CCCCCCCCCCCCCCCCCCCCC2', title: 'Second Track' }
    const profile = { id: 'b6f128db-af80-46c9-b3c1-8c72dd31bb30', username: 'Listener', role: 'user', status: 'active', version: 1 }
    const playlist = { id: 'b6f128db-af80-46c9-b3c1-8c72dd31bb31', title: 'My fixture list', revision: 1, item_count: 0 }
    const wrap = (entry: object) => ({ kind: 'catalog_only', entry })
    const liked = { active: false, pending: false, conflict: false }
    const known = { id: 'b6f128db-af80-46c9-b3c1-8c72dd31bb33', title: nextTrack.title, artists: [], like: liked, duration_ms: 91000, version_kind: 'unknown' }
    let albumCached = false
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(command: string, args?: Record<string, unknown>) {
        if (['catalog_page', 'discover_catalog', 'catalog_discovery', 'metadata_search', 'resolve_local_recording', 'set_liked', 'playlist_insert', 'catalog_artwork'].includes(command)) {
          await Reflect.get(window, 'recordCatalogCall')(command, args)
        }
        switch (command) {
          case 'native_runtime': return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          case 'auth_connect': return profile
          case 'playlist_page': return { items: [playlist], next_cursor: null }
          case 'playlist_items': return { playlist, items: [], next_cursor: null, cached: false }
          case 'playlist_insert': return { ...playlist, revision: 2, item_count: 1 }
          case 'import_jobs': return { scope: 'fixture', jobs: [] }
          case 'followed_artists':
          case 'download_queue': return []
          case 'download_inventory_snapshot': return { revision: 'fixture', items: [] }
          case 'resolve_local_recording': return { id: 'b6f128db-af80-46c9-b3c1-8c72dd31bb32', title: track.title, artists: [], like: liked, duration_ms: track.duration_ms, version_kind: 'unknown' }
          case 'set_liked': return { ...liked, active: true }
          case 'catalog_discovery': return { artists: [], albums: [], tracks: [], partial: false, next_offset: null }
          case 'metadata_search': return { data: { recordings: [] }, stale: false }
          case 'catalog_page': {
            const view = args?.view as { kind: string; scope?: string; id?: string }
            const cached = Boolean(args?.localOnly)
            if (view.kind === 'search') return { items: cached ? [] : [wrap(artist), wrap(homonym)], next_cursor: null, cached, snapshot_status: 'ready' }
            if (view.kind !== 'local_entity') return { items: [], next_cursor: null }
            if (view.scope === 'artist' && view.id === homonym.external_id) return {
              catalog_entity: homonym, items: [wrap(foreign)], cached, next_cursor: null, snapshot_status: 'ready',
            }
            if (view.scope === 'artist') return {
              catalog_entity: artist,
              items: args?.cursor ? [wrap(other), { kind: 'recording', recording: known }] : [wrap(album), wrap(track)],
              cached, next_cursor: args?.cursor ? null : 'fixture-next', snapshot_status: 'ready',
            }
            if (view.scope === 'recording') return { catalog_entity: track, items: [wrap(track)], cached, next_cursor: null, snapshot_status: 'ready' }
            const edition = view.id === other.external_id ? other : album
            if (cached && !albumCached) throw new Error('SERVER_UNREACHABLE')
            if (!cached) albumCached = true
            return {
              catalog_entity: edition,
              items: [wrap(edition === other ? nextTrack : track)],
              cached, next_cursor: null, snapshot_status: 'ready',
            }
          }
          default: return null
        }
      },
    })
  })
  await page.setViewportSize({ width: 1040, height: 700 })
  await page.goto('/')
  await page.locator('#auth-username').fill('Listener')
  await page.locator('#auth-password').fill('synthetic fixture')
  await page.locator('#auth-password').press('Enter')
  await page.locator('#catalog-query').fill('Fixture Artist')
  await page.locator('#catalog-query').press('Enter')
  await expect(page.getByRole('button', { name: /Fixture Artist …AAAAAAA[12] · Local catalog/ })).toHaveCount(2)
  await expect.poll(() => calls.filter(call => ['metadata_search', 'catalog_discovery'].includes(call.command)).length).toBe(2)
  const beforeEntityNavigation = calls.length
  await page.screenshot({ path: test.info().outputPath('same-name-artists-dark.png') })
  await page.getByRole('button', { name: /Fixture Artist …AAAAAAA1 · Local catalog/ }).click()
  await expect(page.locator('#workspace-heading')).toHaveText('Fixture Artist')
  await expect(page.getByText(/not a complete discography/)).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Check metadata online' })).toHaveCount(0)
  await page.screenshot({ path: test.info().outputPath('local-artist-dark.png') })
  await expect(page.getByRole('button', { name: /Same Edition/ })).toHaveCount(1)
  await page.locator('#catalog-more').click()
  await expect(page.getByText('Second Track', { exact: true })).toBeVisible()
  await expect.poll(() => calls.filter(call => call.command === 'catalog_artwork').map(call => call.args?.localOnly)).toEqual([true])
  await expect(page.getByRole('button', { name: /Same Edition/ })).toHaveCount(2)
  await page.getByRole('button', { name: /Same Edition/ }).first().click()
  await expect(page.locator('#workspace-heading')).toHaveText('Same Edition')
  await expect(page.getByText(/Official track and disc numbers are unknown/)).toHaveCount(0)
  await expect(page.getByText('2020', { exact: true })).toBeVisible()
  await expect(page.getByText('Second Track', { exact: true })).toHaveCount(0)
  const row = page.locator('[data-catalog-seed-track]')
  await expect(row.getByText('—', { exact: true }).first()).toBeVisible()
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
  await page.screenshot({ path: test.info().outputPath('local-album-dark.png') })
  expect(calls.slice(beforeEntityNavigation).filter(call => ['metadata_search', 'discover_catalog', 'catalog_discovery'].includes(call.command))).toEqual([])

  await row.getByRole('button', { name: 'Track details: Fixture Track' }).click()
  await expect(page.locator('#workspace-heading')).toHaveText('Fixture Track')
  await expect(page.getByRole('button', { name: 'Fixture Artist', exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Same Edition', exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Check metadata online' })).toBeVisible()
  await page.getByRole('button', { name: 'Check metadata online' }).click()
  await expect.poll(() => calls.slice(beforeEntityNavigation).filter(call => call.command === 'metadata_search').length).toBe(1)

  await page.context().setOffline(true)
  await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false)
  const beforeOffline = calls.length
  await page.getByRole('button', { name: 'Same Edition', exact: true }).click()
  await expect(page.locator('#workspace-heading')).toHaveText('Same Edition')
  await expect(row.getByText('Fixture Track', { exact: true })).toBeVisible()
  await expect(page.getByText(/Official track and disc numbers are unknown/)).toHaveCount(0)
  await expect(page.getByText('Showing the local copy.')).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Check metadata online' })).toHaveCount(0)
  expect(calls.slice(beforeOffline).filter(call => call.command === 'catalog_page').map(call => call.args?.localOnly)).toEqual([true])
  await page.evaluate(() => { document.documentElement.dataset.theme = 'light' })
  await page.screenshot({ path: test.info().outputPath('local-album-light-offline.png') })

  await page.context().setOffline(false)
  await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(true)
  await row.getByRole('button', { name: 'Track details: Fixture Track' }).click()
  await expect(page.locator('#workspace-heading')).toHaveText('Fixture Track')
  await row.getByRole('button', { name: 'Add to playlist: Fixture Track' }).click()
  const picker = page.getByRole('dialog', { name: 'Add to playlist' })
  await picker.getByRole('button', { name: /My fixture list/ }).click()
  await picker.getByRole('button', { name: 'Add', exact: true }).click()
  await expect.poll(() => calls.find(call => call.command === 'playlist_insert')?.args?.input)
    .toMatchObject({ recording_id: 'b6f128db-af80-46c9-b3c1-8c72dd31bb32', action: 'insert' })
  await expect(page.locator('#workspace-heading')).toHaveText('My fixture list')
  await page.goBack()
  await expect(page.locator('#workspace-heading')).toHaveText('Fixture Track')
  await row.getByRole('button', { name: 'Like Fixture Track' }).click()
  await expect.poll(() => calls.find(call => call.command === 'set_liked')?.args)
    .toMatchObject({ recordingId: 'b6f128db-af80-46c9-b3c1-8c72dd31bb32', active: true })
  expect(calls.filter(call => call.command === 'resolve_local_recording').map(call => call.args?.intent)).toEqual(['playlist', 'like'])
  const prior = calls.length
  await page.locator('#catalog-query').fill('https://open.spotify.com/artist/AAAAAAAAAAAAAAAAAAAAA2?si=fixture')
  await page.locator('#catalog-query').press('Enter')
  await expect(page.getByText('Unrelated release track', { exact: true })).toBeVisible()
  await expect(page.getByText('Fixture Track', { exact: true })).toHaveCount(0)
  // A delayed refresh of the previous track after the like is unrelated to this navigation.
  const artistReads = calls.slice(prior).filter(call => call.command === 'catalog_page').map(call => call.args?.view)
    .filter((view) => {
      const target = view as { kind?: string; scope?: string } | undefined
      return target?.kind === 'search' || target?.scope === 'artist'
    })
  expect(artistReads.length).toBeGreaterThan(0)
  for (const view of artistReads) expect(view).toEqual({ kind: 'local_entity', scope: 'artist', id: 'AAAAAAAAAAAAAAAAAAAAA2' })
  expect(calls.slice(prior).some(call => ['metadata_search', 'discover_catalog', 'catalog_discovery'].includes(call.command))).toBe(false)

})
