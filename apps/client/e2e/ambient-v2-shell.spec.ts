import { expect, test } from '@playwright/test'

test('Ambient Glass desktop uses the Penpot compact mix cascade and library widths', async ({ page }, info) => {
  await page.setViewportSize({ width: 1866, height: 900 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'ru')
    localStorage.setItem('meowwave.theme', 'dark')
    const artist = { id: 'fixture-artist', name: 'Fixture Artist' }
    const daily = { id: 'fixture-daily', kind: 'daily_mix', slot: '2026-12-22', state: 'ready', title_vars: { familiar_count: 2, new_count: 2 }, published_at: '2026-12-22T05:00:00Z' }
    const tracks = Array.from({ length: 4 }, (_, index) => ({
      position: index,
      recording: { id: `fixture-track-${index}`, title: `Track ${index + 1}`, artists: [artist], duration_ms: 180000, version_kind: 'original' },
    }))
    let current: typeof tracks[number]['recording'] | undefined
    const audio = () => ({ generation: 1, title: current?.title ?? null, track_id: current?.id,
      state: current ? 'playing' : 'idle', position_ms: current ? 25_000 : 0, duration_ms: current?.duration_ms,
      can_seek: Boolean(current), volume: 0.5 })
    const artwork = (id: string) => {
      const canvas = document.createElement('canvas')
      canvas.width = canvas.height = 128
      const ctx = canvas.getContext('2d')!
      ctx.fillStyle = ['#275a7d', '#9d4d67', '#a68a48', '#49766a'][Number(id.at(-1)) % 4] ?? '#47516c'
      ctx.fillRect(0, 0, 128, 128)
      return canvas.toDataURL()
    }
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, unknown>) {
        if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
        if (name === 'auth_profile' || name === 'auth_connect') return { id: 'fixture', username: 'Listener', role: 'user', status: 'active', version: 1 }
        if (name === 'catalog_artwork') return artwork(String(args?.id))
        if (name === 'playlist_page') return { items: [{ id: 'fixture-playlist', title: 'Anime On Replay', revision: 1, item_count: 76 }], next_cursor: null }
        if (name === 'catalog_page') return { items: [], next_cursor: null }
        if (name === 'followed_artists' || name === 'download_queue' || name === 'saved_albums') return []
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (name === 'download_inventory_snapshot') return args?.reconcile ? { revision: 'fixture', unavailable_ids: [] } : { revision: 'fixture', preview_total: 1, items: [{
          recording_id: tracks[1]!.recording.id, title: tracks[1]!.recording.title, duration_ms: 180000, size_bytes: 1000,
          file_details: { delivery: 'local_import', origin: null, audio: { container: 'flac', codec: 'flac', sample_rate: 44100, bit_depth: 16 } },
        }] }
        if (name === 'player_recording') return tracks.find(item => item.recording.id === args?.recordingId)?.recording ?? null
        if (name === 'catalog_metadata') return Object.fromEntries(tracks.map(item => [item.recording.id, { ...item.recording, like: { active: item.position === 0, pending: false, conflict: false } }]))
        if (name === 'audio_open_catalog_source' || name === 'audio_open_managed') {
          current = tracks.find(item => item.recording.id === args?.recordingId)?.recording
          return audio()
        }
        if (name === 'audio_control') return audio()
        if (name === 'lyrics_resolve') return { error: null, cached: false, text: {
          format: 'lrc', offset_ms: 0, lines: Array.from({ length: 14 }, (_, index) => ({ timestamp_ms: index * 5000, text: `Fixture lyric line ${index + 1}` })),
        } }
        if (name === 'recommendations' || name === 'recommendation_cached') {
          const action = args?.action as { operation?: string; kind?: string; collection_id?: string }
          if (action.operation === 'collections' && action.kind === 'daily_mix') return { items: [daily], has_more: false }
          if (action.operation === 'items' && action.collection_id === daily.id) return { collection: daily, items: tracks, has_more: false }
          if (action.operation === 'listening_collections' && (action as { view?: string }).view === 'collections') return {
            items: Array.from({ length: 9 }, (_, index) => ({ kind: 'album', id: `recent-${index}`, release: { id: `release-${index}`, title: `Album ${index + 1}`, type: 'album', artists: [artist] } })),
            has_more: false,
          }
          return { items: [], has_more: false }
        }
        return null
      },
      transformCallback() { return 0 },
    })
  })
  await page.goto('/')
  const expand = page.getByRole('button', { name: 'Развернуть медиатеку' })
  if (await expand.isVisible()) await expand.click()
  const mix = page.locator('[data-daily-mix-card]')
  await expect(mix).toBeVisible()
  const cascade = mix.locator('[data-artwork-cascade="compact"]')
  await expect(cascade.locator('img:visible')).toHaveCount(3)
  const boxes = await cascade.locator(':scope > span:visible').evaluateAll(elements => elements.map(el => {
    const rect = el.getBoundingClientRect()
    return { x: rect.x, y: rect.y, width: rect.width, height: rect.height }
  }))
  expect(boxes.map(box => [box.width, box.height])).toEqual([[64, 64], [64, 64], [64, 64]])
  expect(boxes[1]!.x - boxes[0]!.x).toBe(22)
  expect(boxes[2]!.x - boxes[1]!.x).toBe(22)
  expect(boxes.every(box => box.y === boxes[0]!.y)).toBe(true)
  await expect.poll(async () => {
    const box = (await mix.boundingBox())!
    return { x: Math.round(box.x), y: Math.round(box.y), width: Math.round(box.width), height: Math.round(box.height) }
  }).toEqual({ x: 1376, y: 100, width: 470, height: 96 })
  const firstCover = page.getByRole('region', { name: 'Недавние', exact: true }).locator('img').first()
  await expect(firstCover).toBeVisible()
  await expect.poll(async () => {
    const box = (await firstCover.boundingBox())!
    return { x: Math.round(box.x), y: Math.round(box.y), width: Math.round(box.width), height: Math.round(box.height) }
  }).toEqual({ x: 328, y: 278, width: 150, height: 150 })
  await page.evaluate(() => document.fonts.ready)
  await page.screenshot({ path: info.outputPath('03-home-compact-mix.png'), animations: 'disabled' })
  await page.locator('#toggle-media-library').click()
  await expect.poll(async () => Math.round((await page.locator('#media-library').boundingBox())!.width)).toBe(84)
  await expect.poll(async () => Math.round((await page.locator('[data-library-layout] > main').boundingBox())!.width)).toBe(1722)
  await page.screenshot({ path: info.outputPath('22-compact-library.png'), animations: 'disabled' })
  await page.locator('#toggle-media-library').click()
  const mixImages = await cascade.locator('img:visible').evaluateAll(elements => elements.map(el => (el as HTMLImageElement).src))
  await mix.click()
  const headerCascade = page.locator('[data-collection-header] [data-artwork-cascade="header"]')
  await expect(headerCascade.locator('img:visible')).toHaveCount(3)
  await expect.poll(async () => headerCascade.locator('img:visible').evaluateAll(elements => elements.map(el => (el as HTMLImageElement).src))).toEqual(mixImages)
  await expect.poll(async () => {
    const box = (await headerCascade.boundingBox())!
    return Object.fromEntries(Object.entries(box).map(([name, value]) => [name, Math.round(value)]))
  }).toEqual({ x: 328, y: 122, width: 312, height: 184 })
  const headTiles = await headerCascade.locator(':scope > span:visible').evaluateAll(elements => elements.map(el => el.getBoundingClientRect().toJSON()))
  expect(headTiles.map(tile => [tile.width, tile.height])).toEqual([[184, 184], [184, 184], [184, 184]])
  expect(headTiles[1]!.x - headTiles[0]!.x).toBe(64)
  expect(headTiles[2]!.x - headTiles[1]!.x).toBe(64)
  await expect(page.locator('[data-daily-mix-metrics]')).toBeVisible()
  await expect.poll(async () => Math.round((await page.locator('[data-track-list] [data-track-row]').first().boundingBox())!.y)).toBe(410)
  await expect.poll(async () => Math.round((await page.locator('[data-track-list]').boundingBox())!.y)).toBe(349)
  await page.screenshot({ path: info.outputPath('28-daily-mix-desktop.png'), animations: 'disabled' })
  await page.getByRole('button', { name: 'Воспроизвести «Track 1»' }).click()
  await expect(page.locator('#toggle-lyrics')).toBeVisible()
  await page.locator('#catalog-search').getByRole('button', { name: 'Главная', exact: true }).click()
  await page.locator('#toggle-lyrics').click()
  const lyrics = page.locator('#lyrics-panel')
  await expect(lyrics).toBeVisible()
  await expect(lyrics.getByText('Fixture lyric line 6', { exact: true })).toBeVisible()
  await expect(lyrics.locator('[aria-current="true"]')).toContainText('Fixture lyric line 6')
  await expect.poll(async () => {
    const active = (await lyrics.locator('[aria-current="true"]').boundingBox())!
    return Math.round(active.y)
  }).toBeGreaterThan(430)
  await expect.poll(async () => Math.round((await lyrics.locator('[aria-current="true"]').boundingBox())!.y)).toBeLessThan(510)
  await page.screenshot({ path: info.outputPath('06-lyrics.png'), animations: 'disabled' })
  await page.locator('#toggle-playback-panel').click()
  await expect(page.locator('#playback-panel')).toBeVisible()
  await expect(page.locator('#playback-context')).toContainText('Track 2')
  await expect(page.locator('#playback-context [data-track-row]').filter({ hasText: 'Track 2' }).locator('[data-track-download-quality]')).toHaveText('FLAC')
  await page.screenshot({ path: info.outputPath('05-queue.png'), animations: 'disabled' })
})
