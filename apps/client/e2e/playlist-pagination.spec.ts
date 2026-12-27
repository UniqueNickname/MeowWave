import { expect, test } from '@playwright/test'

test('large playlist progressively loads all 841 tracks without scrolling and plays the complete queue', async ({ page }, info) => {
  test.setTimeout(75_000)
  await page.setViewportSize({ width: 1866, height: 900 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'ru')
    const id = (index: number) => `00000000-0000-4000-8000-${String(index).padStart(12, '0')}`
    const artist = { id: id(9000), name: 'Fixture artist' }
    const playlist = { id: id(9001), title: 'Large fixture playlist', revision: 1, item_count: 841 }
    const items = Array.from({ length: playlist.item_count }, (_, index) => {
      const recording = { id: id(index + 1), title: `Fixture track ${String(index + 1).padStart(3, '0')}`, artists: [artist], duration_ms: 180000, version_kind: 'original' }
      return { id: id(index + 1000), recording_id: recording.id, recording, position: index, added_at: 1700000000000 }
    })
    let current: typeof items[number]['recording'] | undefined
    let generation = 1
    const audio = () => ({ generation, title: current?.title ?? null, track_id: current?.id, state: current ? 'playing' : 'idle', position_ms: 0, duration_ms: current?.duration_ms ?? null, volume: 0.5, can_seek: Boolean(current) })
    const calls = { cursors: [] as (string | null)[], opens: [] as string[], allowedOffset: 0 }
    Reflect.set(window, 'playlistPaginationCalls', calls)
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, unknown>) {
        if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
        if (name === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
        if (name === 'playlist_page') return { items: [playlist], next_cursor: null }
        if (name === 'playlist_items') {
          const cursor = args?.cursor as string | null
          calls.cursors.push(cursor)
          const offset = Number(cursor ?? 0)
          const next = offset + 20
          // Hold continuation responses so each intermediate rendered window can be verified.
          while (offset > calls.allowedOffset) await new Promise(resolve => setTimeout(resolve, 10))
          return { playlist, items: items.slice(offset, next), next_cursor: next < items.length ? String(next) : null, cached: Boolean(args?.localOnly) }
        }
        if (name === 'catalog_page') return { items: [], next_cursor: null }
        if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
        if (name === 'catalog_metadata') return Object.fromEntries(items.filter(item => (args?.recordingIds as string[] | undefined)?.includes(item.recording.id)).map(item => [item.recording.id, item.recording]))
        if (name === 'player_recording') return items.find(item => item.recording.id === args?.recordingId)?.recording ?? null
        if (name === 'audio_open_catalog_source') {
          calls.opens.push(String(args?.recordingId))
          current = items.find(item => item.recording.id === args?.recordingId)?.recording
          generation = Number(args?.generation ?? generation + 1)
          return audio()
        }
        if (name === 'audio_prefetch_catalog_source') return true
        if (name === 'audio_control') return audio()
        if (name === 'search_music') throw new Error('No external audio search in this fixture')
        if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        return null
      },
      transformCallback() { return 0 },
    })
  })
  await page.goto('/')
  await page.locator('#auth-username').fill('Listener')
  await page.locator('#auth-password').fill('synthetic fixture')
  await page.locator('#auth-password').press('Enter')
  const expand = page.getByRole('button', { name: 'Развернуть медиатеку' })
  if (await expand.isVisible()) await expand.click()
  await page.locator('#media-library [title="Large fixture playlist"]').click()
  const list = page.locator('main [data-track-list]')
  const rows = list.locator('[data-track-row]')
  const calls = () => page.evaluate(() => Reflect.get(window, 'playlistPaginationCalls'))
  const play = page.getByRole('button', { name: 'Воспроизвести по порядку', exact: true })
  const shuffle = page.getByRole('button', { name: 'Воспроизвести в случайном порядке', exact: true })
  await expect(rows).toHaveCount(20)
  await expect(rows.last()).toContainText('Fixture track 020')
  await expect(play).toBeEnabled()
  await expect.poll(async () => (await calls()).cursors.filter(Boolean)).toEqual(['20'])
  await expect(page.getByRole('button', { name: 'Загрузить ещё', exact: true })).toHaveCount(0)
  await page.screenshot({ path: info.outputPath('playlist-initial-20.png'), animations: 'disabled' })

  await page.evaluate(() => { Reflect.get(window, 'playlistPaginationCalls').allowedOffset = 20 })
  await expect(rows).toHaveCount(40)
  await expect(rows.last()).toContainText('Fixture track 040')
  await expect.poll(async () => (await calls()).cursors.filter(Boolean)).toEqual(['20', '40'])
  expect(await page.locator('main').evaluate(element => element.scrollTop)).toBe(0)
  await page.screenshot({ path: info.outputPath('playlist-background-40.png'), animations: 'disabled' })

  await page.evaluate(() => { Reflect.get(window, 'playlistPaginationCalls').allowedOffset = Infinity })
  await expect(rows).toHaveCount(841, { timeout: 60_000 })
  await expect(rows.last()).toContainText('Fixture track 841')
  expect(await page.locator('main').evaluate(element => element.scrollTop)).toBe(0)
  expect((await calls()).cursors.filter(Boolean)).toEqual(Array.from({ length: 42 }, (_, index) => String((index + 1) * 20)))
  await play.click()
  await expect.poll(async () => (await calls()).opens.at(-1)).toBe('00000000-0000-4000-8000-000000000001')
  const queue = page.locator('#playback-context li')
  await page.locator('#toggle-playback-panel').click()
  await expect(queue).toHaveCount(841)
  await expect(queue.last()).toContainText('Fixture track 841')
  await page.locator('#toggle-playback-panel').click()

  await page.evaluate(() => { Math.random = () => 0.999999 })
  await shuffle.click()
  await expect.poll(async () => (await calls()).opens.at(-1)).toBe('00000000-0000-4000-8000-000000000841')
  await page.locator('#toggle-playback-panel').click()
  await expect(queue).toHaveCount(841)
  await page.locator('#toggle-playback-panel').click()
  expect((await calls()).cursors.filter(Boolean)).toEqual(Array.from({ length: 42 }, (_, index) => String((index + 1) * 20)))

  await page.locator('main').evaluate(element => { element.scrollTop = element.scrollHeight })
  await expect(rows).toHaveCount(841)
  await expect(rows.last()).toContainText('Fixture track 841')
  expect((await calls()).cursors.filter(Boolean)).toHaveLength(42)
  await rows.nth(49).getByRole('button', { name: /Fixture track 050/ }).first().click()
  await expect.poll(async () => (await calls()).opens.at(-1)).toBe('00000000-0000-4000-8000-000000000050')
  await page.screenshot({ path: info.outputPath('playlist-complete.png'), animations: 'disabled' })
})
