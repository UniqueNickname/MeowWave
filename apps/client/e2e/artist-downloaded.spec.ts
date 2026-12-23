import { expect, test } from '@playwright/test'

const artistId = '321305ac-7f31-4e9a-895b-50b2af271288'
const first = '50687c1c-38a1-4158-90db-40840c64a700'
const second = '50687c1c-38a1-4158-90db-40840c64a701'
const namesake = '50687c1c-38a1-4158-90db-40840c64a702'
const unavailable = '50687c1c-38a1-4158-90db-40840c64a703'

for (const { withDownloads, width, theme } of [
  { withDownloads: false, width: 530, theme: 'light' },
  { withDownloads: true, width: 1360, theme: 'dark' },
  { withDownloads: true, width: 530, theme: 'light' },
]) {
  test(`artist downloaded shortcut only exposes verified local tracks (${withDownloads}, ${theme})`, async ({ page }, info) => {
    await page.setViewportSize({ width, height: 1000 })
    await page.addInitScript(({ artistId, first, second, namesake, unavailable, withDownloads, theme }) => {
      localStorage.setItem('meowwave.locale', 'en')
      localStorage.setItem('meowwave.theme', theme)
      const user = { status: 'active', username: 'Listener', id: 'fixture', role: 'user', version: 1 }
      const artist = { id: artistId, name: 'Fixture Artist', artwork: null }
      const album = { id: '3214', title: 'An ordinary album', artist, artwork: 'https://cdn-images.dzcdn.net/images/cover/fixture/250x250.jpg', release_type: 'album' }
      const image = (color: string) => {
        const canvas = document.createElement('canvas')
        canvas.width = canvas.height = 24
        const context = canvas.getContext('2d')!
        context.fillStyle = color
        context.fillRect(0, 0, 24, 24)
        return canvas.toDataURL('image/png')
      }
      const albumCover = image('#168899')
      const trackCover = image('#f65b5b')
      Reflect.set(window, 'artistDownloadedArtwork', { albumCover, trackCover })
      const publicIds = { 'mc-b-15': artistId }
      const makeFile = (recording_id: string, title: string, discovery_artist_id: string, saved_at: number) => ({
        recording_id, title, discovery_artist_id, saved_at, artist: artist.name, album: album.title, discovery_album_id: recording_id === second ? undefined : album.id,
        size_bytes: 1024, duration_ms: 180000,
        file_details: { delivery: 'local_import', origin: null, audio: recording_id === first
          ? { container: 'flac', codec: 'flac', bitrate: null, sample_rate: 44100, bit_depth: 16 }
          : { container: 'mp3', codec: 'mp3', bitrate: 320000, sample_rate: 44100 } },
      })
      const files = [makeFile(namesake, 'Same name, different artist', 'mc-b-22', 3), makeFile(unavailable, 'Missing file', 'mc-b-15', 4)]
      if (withDownloads) files.push(makeFile(first, 'First downloaded track', 'mc-b-15', 2), makeFile(second, 'Second downloaded track', 'mc-b-15', 1))
      const liked = new Set([first])
      const likeCalls: unknown[] = []
      const removeCalls: unknown[] = []
      const upgradeCalls: unknown[] = []
      Reflect.set(window, 'artistDownloadedCalls', { likeCalls, removeCalls, upgradeCalls })
      Reflect.set(window, 'artistBackgroundTransfer', withDownloads)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return user
          if (name === 'catalog_artist_profile') return artist
          if (name === 'catalog_artwork') return args?.kind === 'recording' && args.id === first ? trackCover : null
          if (name === 'discovery_artwork') return args?.url === album.artwork ? albumCover : null
          if (name === 'catalog_metadata') return Object.fromEntries(files.filter(item => (args?.recordingIds as string[] | undefined)?.includes(item.recording_id))
            .map(item => [item.recording_id, { id: item.recording_id, title: item.title, artists: [artist], version_kind: 'unknown',
              duration_ms: item.duration_ms, metadata: { revision: 1, status: 'provider', album_title: album.title, discovery_album_id: album.id }, like: { active: liked.has(item.recording_id), pending: false, conflict: false } }]))
          if (name === 'set_liked') {
            likeCalls.push(args)
            if (args?.active) liked.add(String(args.recordingId))
            else liked.delete(String(args?.recordingId))
            return null
          }
          if (name === 'download_start' && args?.upgrade) {
            upgradeCalls.push(args)
            return null
          }
          if (name === 'download_remove') {
            removeCalls.push(args)
            const index = files.findIndex(item => item.recording_id === args?.recordingId)
            if (index >= 0) files.splice(index, 1)
            return null
          }
          if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          if (name === 'catalog_page' || name === 'playlist_page') return { items: [], next_cursor: null, cached: false }
          if (name === 'catalog_discovery') return { artists: [artist], albums: [album], tracks: [], partial: false, next_offset: null, canonical_artists: publicIds }
          if (name === 'artist_release_visibility') return { release_visibility_ids: { '3214': '3214' }, hidden_releases: [] }
          if (name === 'download_inventory_snapshot') return args?.reconcile
            ? { revision: 'one', unavailable_ids: [unavailable] } : { revision: 'one', items: files, preview_total: files.length }
          if (name === 'download_status') return Reflect.get(window, 'artistBackgroundTransfer')
            ? { recording_id: unavailable, phase: 'downloading', bytes: 1024, error: null } : null
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          return null
        },
        transformCallback() { return 0 },
      })
    }, { artistId, first, second, namesake, unavailable, withDownloads, theme })

    await page.goto(`/#/artist/${artistId}?title=Fixture%20Artist`)
    const login = page.locator('#auth-username')
    if (await login.isVisible()) {
      await login.fill('Listener')
      await page.locator('#auth-password').fill('synthetic fixture')
      await page.locator('#auth-password').press('Enter')
    }
    const albums = page.getByRole('region', { name: 'Discography', exact: true })
    await expect(albums.getByRole('button', { name: /^An ordinary album/ })).toBeVisible()
    const shortcut = albums.getByRole('button', { name: 'Downloaded', exact: true })
    if (!withDownloads) {
      await expect(shortcut).toHaveCount(0)
      return
    }
    await expect(albums.getByRole('button').first()).toHaveAccessibleName('Downloaded')
    await page.screenshot({ path: info.outputPath('artist-downloaded-card.png'), animations: 'disabled' })
    const discographyType = await page.locator('#artist-discography-tab').evaluate(el => {
      const style = getComputedStyle(el)
      return [style.fontSize, style.fontWeight, style.lineHeight]
    })
    await shortcut.click()
    await expect(page).toHaveURL(/artistDownloads=1/)
    const collection = page.getByRole('region', { name: 'Downloaded', exact: true })
    await expect(collection.getByText('First downloaded track', { exact: true })).toBeVisible()
    await expect(collection.getByText('Second downloaded track', { exact: true })).toBeVisible()
    const downloadedType = await collection.getByRole('heading', { name: 'Downloaded' }).evaluate(el => {
      const style = getComputedStyle(el)
      return [style.fontSize, style.fontWeight, style.lineHeight]
    })
    expect(downloadedType).toEqual(discographyType)
    const header = page.locator('#artist-header-actions')
    await expect(header.getByRole('button', { name: 'Play in order' })).toBeVisible()
    await expect(header.getByRole('button', { name: 'Shuffle play' })).toBeVisible()
    await expect(collection.locator('[data-collection-actions]')).toHaveCount(0)
    await expect(collection.getByRole('button', { name: 'More actions for First downloaded track' })).toBeVisible()
    await expect(collection.getByText('Same name, different artist')).toHaveCount(0)
    await expect(collection.getByText('Missing file')).toHaveCount(0)
    const firstRow = collection.locator('[data-track-row]').filter({ hasText: 'First downloaded track' })
    const secondRow = collection.locator('[data-track-row]').filter({ hasText: 'Second downloaded track' })
    const { albumCover, trackCover } = await page.evaluate(() => Reflect.get(window, 'artistDownloadedArtwork'))
    await expect(firstRow.locator('img')).toHaveAttribute('src', trackCover)
    await expect(secondRow.locator('img')).toHaveAttribute('src', albumCover)
    await expect(firstRow.locator('[data-track-download-quality]')).toHaveText('FLAC')
    await expect(secondRow.locator('[data-track-download-quality]')).toHaveText('MP3 320')
    const firstLike = firstRow.getByRole('button', { name: 'Like First downloaded track' })
    const secondLike = secondRow.getByRole('button', { name: 'Like Second downloaded track' })
    await expect(firstLike).toHaveAttribute('aria-pressed', 'true')
    await expect(secondLike).toBeEnabled()
    await expect(secondLike).toHaveAttribute('aria-pressed', 'false')
    await secondRow.hover()
    await secondLike.click()
    await expect(secondLike).toHaveAttribute('aria-pressed', 'true')
    await expect.poll(() => page.evaluate(() => Reflect.get(window, 'artistDownloadedCalls').likeCalls)).toEqual([
      expect.objectContaining({ recordingId: second, active: true }),
    ])
    await page.screenshot({ path: info.outputPath('artist-downloaded-playlist.png'), animations: 'disabled' })
    await firstRow.getByRole('button', { name: /^First downloaded track downloaded/ }).click()
    const confirmation = page.getByRole('dialog', { name: 'What to do with the downloaded file?' })
    await expect(confirmation).toBeVisible()
    await expect(confirmation.getByRole('button', { name: 'Find better quality' })).toBeDisabled()
    await expect(confirmation.getByRole('button', { name: 'Remove', exact: true })).toBeDisabled()
    await expect(confirmation.getByRole('button', { name: 'Keep' })).toBeEnabled()
    await expect(confirmation.getByRole('status')).toContainText('Wait for the current download')
    await page.screenshot({ path: info.outputPath('download-quality-busy-dialog.png'), animations: 'disabled' })
    await page.evaluate(() => Reflect.set(window, 'artistBackgroundTransfer', false))
    await expect(confirmation.getByRole('button', { name: 'Find better quality' })).toBeEnabled()
    await expect(confirmation.getByRole('button', { name: 'Remove', exact: true })).toBeEnabled()
    await page.screenshot({ path: info.outputPath('download-quality-dialog.png'), animations: 'disabled' })
    await confirmation.getByRole('button', { name: 'Keep' }).click()
    expect(await page.evaluate(() => Reflect.get(window, 'artistDownloadedCalls').removeCalls)).toEqual([])
    await secondRow.getByRole('button', { name: /^Second downloaded track downloaded/ }).click()
    await confirmation.getByRole('button', { name: 'Find better quality' }).click()
    await expect.poll(() => page.evaluate(() => Reflect.get(window, 'artistDownloadedCalls').upgradeCalls)).toEqual([{ recordingId: second, upgrade: true }])
    await expect(confirmation).toHaveCount(0)
    await expect(secondRow).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, 'artistDownloadedCalls').removeCalls)).toEqual([])
    await firstRow.getByRole('button', { name: /^First downloaded track downloaded/ }).click()
    await confirmation.getByRole('button', { name: 'Remove', exact: true }).click()
    await expect.poll(() => page.evaluate(() => Reflect.get(window, 'artistDownloadedCalls').removeCalls)).toEqual([{ recordingId: first }])
    await expect(firstRow).toHaveCount(0)
    await expect(secondRow).toBeVisible()
    await page.goBack()
    await expect(shortcut).toBeVisible()
  })
}
