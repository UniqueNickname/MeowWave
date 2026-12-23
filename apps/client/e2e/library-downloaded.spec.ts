import { expect, test } from '@playwright/test'

const fixtures = [
  { width: 1866, height: 900, locale: 'ru', title: 'Скачанные треки', play: 'Воспроизвести по порядку', shuffle: 'Воспроизвести в случайном порядке', count: 45 },
  { width: 850, height: 960, locale: 'en', title: 'Downloaded tracks', play: 'Play in order', shuffle: 'Shuffle play', count: 45 },
  { width: 1866, height: 900, locale: 'en', title: 'Downloaded tracks', play: 'Play in order', shuffle: 'Shuffle play', count: 0 },
] as const

for (const fixture of fixtures) {
  test(`local library uses complete verified queue, scroll batches and no catalog rows (${fixture.width}, ${fixture.locale}, ${fixture.count})`, async ({ page }, info) => {
    test.setTimeout(30_000)
    // All data and native responses are synthetic; only the actual browser UI is exercised.
    await page.setViewportSize({ width: fixture.width, height: fixture.height })
    await page.addInitScript(({ count, locale }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', 'dark')
      const user = { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
      const id = (index: number) => `00000000-0000-4000-8000-${String(index).padStart(12, '0')}`
      const local = Array.from({ length: count }, (_, index) => ({
        recording_id: id(index + 1), title: `Local track ${String(index + 1).padStart(2, '0')}`,
        size_bytes: 1024, duration_ms: 180000, saved_at: count - index,
        artist: index === 0 ? 'Artist with a very long name for layout verification' : 'Fixture artist',
        album: 'Fixture album',
        asset_id: id(index + 1000),
        file_details: { delivery: 'direct', origin: null, audio: { container: 'flac', codec: 'flac', bitrate: null, sample_rate: 44100, bit_depth: 16 } },
      }))
      const missing = { recording_id: id(999), title: 'Missing local file', size_bytes: 1024, duration_ms: 180000, saved_at: count + 1 }
      const all = [missing, ...local]
      let current: typeof local[number] | undefined
      let generation = 1
      const audio = () => ({ generation, title: current?.title ?? null, track_id: current?.recording_id, state: current ? 'playing' : 'idle', position_ms: 0, duration_ms: current?.duration_ms ?? null, volume: 0.5, can_seek: Boolean(current) })
      const calls = { opens: [] as string[], catalog: [] as unknown[], source: [] as string[] }
      Reflect.set(window, 'libraryDownloadedCalls', calls)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return user
          if (name === 'catalog_page') {
            calls.catalog.push(args)
            return { items: [{ kind: 'recording', recording: { id: id(777), title: 'Catalog only song', artists: [], duration_ms: 180000, version_kind: 'unknown' } }], next_cursor: null }
          }
          if (name === 'playlist_page') return { items: [], next_cursor: null }
          if (name === 'download_inventory_snapshot') {
            if (args?.recordingIds) {
              return { revision: 'fixture', items: local.filter(item => (args.recordingIds as string[]).includes(item.recording_id)) }
            }
            if (args?.reconcile) return { revision: 'fixture', unavailable_ids: [missing.recording_id] }
            if (args?.preview) return { revision: 'fixture', items: all.slice(0, 40), preview_total: all.length }
            return args?.knownRevision === 'fixture' ? { revision: 'fixture' } : { revision: 'fixture', items: all }
          }
          if (name === 'catalog_artwork') {
            const canvas = document.createElement('canvas')
            canvas.width = canvas.height = 24
            const context = canvas.getContext('2d')!
            context.fillStyle = '#367f8c'
            context.fillRect(0, 0, 24, 24)
            return canvas.toDataURL()
          }
          if (name === 'catalog_metadata') return Object.fromEntries(local.filter(item => (args?.recordingIds as string[] | undefined)?.includes(item.recording_id))
            .map(item => [item.recording_id, { id: item.recording_id, title: item.title, artists: [], duration_ms: item.duration_ms, version_kind: 'unknown', like: { active: false, conflict: false, pending: false } }]))
          if (name === 'audio_open_managed') {
            calls.opens.push(String(args?.recordingId))
            current = local.find(item => item.recording_id === args?.recordingId)
            generation = Number(args?.generation ?? generation + 1)
            return audio()
          }
          if (name === 'audio_open_catalog_source' || name === 'audio_prefetch_catalog_source' || name === 'search_music') {
            calls.source.push(name)
            return null
          }
          if (name === 'audio_control') return audio()
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          return null
        },
        transformCallback() { return 0 },
      })
    }, fixture)
    await page.goto('/')
    await page.locator('#open-library').click()
    await expect(page).toHaveURL(/#\/library$/)
    await expect(page.locator('#library-playlists-card')).toBeVisible()
    const library = page.getByRole('region', { name: fixture.title, exact: true })
    const rows = library.locator('[data-track-row]')
    const calls = () => page.evaluate(() => Reflect.get(window, 'libraryDownloadedCalls'))
    if (!fixture.count) {
      await expect(library).toHaveCount(0)
      expect((await calls()).catalog).not.toContainEqual(expect.objectContaining({ view: { kind: 'recent' } }))
      await page.screenshot({ path: info.outputPath('library-empty.png'), animations: 'disabled' })
      return
    }
    const play = library.getByRole('button', { name: fixture.play, exact: true })
    const shuffle = library.getByRole('button', { name: fixture.shuffle, exact: true })
    await expect(play).toBeEnabled()
    await expect(rows).toHaveCount(20)
    await expect(rows.first()).toContainText('Local track 01')
    await expect(rows.last()).toContainText('Local track 20')
    await expect(library.getByText('Missing local file')).toHaveCount(0)
    await expect(library.getByText('Catalog only song')).toHaveCount(0)
    expect((await calls()).catalog).not.toContainEqual(expect.objectContaining({ view: { kind: 'recent' } }))
    await page.screenshot({ path: info.outputPath(`library-${fixture.locale}.png`), animations: 'disabled' })
    await play.click()
    await expect.poll(async () => (await calls()).opens.at(-1)).toBe('00000000-0000-4000-8000-000000000001')
    await page.locator('#toggle-playback-panel').click()
    await expect(page.locator('#playback-context li')).toHaveCount(45)
    await expect(page.locator('#playback-context li').last()).toContainText('Local track 45')
    await page.locator('#toggle-playback-panel').click()
    await page.evaluate(() => { Math.random = () => 0.999999 })
    await shuffle.click()
    await expect.poll(async () => (await calls()).opens.at(-1)).toBe('00000000-0000-4000-8000-000000000045')
    await page.locator('#toggle-playback-panel').click()
    await expect(page.locator('#playback-context li')).toHaveCount(45)
    await page.locator('#toggle-playback-panel').click()

    await page.locator('main').evaluate(element => { element.scrollTop = element.scrollHeight })
    await expect(rows).toHaveCount(40)
    await page.locator('main').evaluate(element => { element.scrollTop = element.scrollHeight })
    await expect(rows).toHaveCount(45)
    await expect(rows.last()).toContainText('Local track 45')
    await rows.nth(24).getByRole('button', { name: /Local track 25/ }).first().click()
    await expect.poll(async () => (await calls()).opens.at(-1)).toBe('00000000-0000-4000-8000-000000000025')
    expect((await calls()).source).toEqual([])
    await expect.poll(() => page.locator('main').evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
    await page.screenshot({ path: info.outputPath(`library-scroll-${fixture.locale}.png`), animations: 'disabled' })
  })
}
