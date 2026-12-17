import { expect, test } from '@playwright/test'

test('assisted source requires confirmation and hands the exact download off to the queue', async ({ page }) => {
  const track = 'https://open.spotify.com/track/0123456789AbCdEfGhIjKl'
  const calls: unknown[] = []
  await page.exposeFunction('captureNativeRequest', (args: unknown) => {
    calls.push(args)
    return calls.length > 1
  })
  await page.addInitScript((knownTrack) => {
    const failed = { operation_id: 'fixture', recording_id: 'fixture-track', title: 'Fixture track', phase: 'retry', error: 'EXTERNAL_SOURCE_MISSING' }
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(command: string, args?: Record<string, unknown>) {
        if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
        if (command === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
        if (command === 'playlist_page' || command === 'catalog_page') return { items: [], next_cursor: null }
        if (command === 'followed_artists') return []
        if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (command === 'download_queue') return [{ ...failed, source_key: 'local-file' }]
        if (command === 'download_inventory_snapshot') return { revision: 'initial', items: [] }
        if (command === 'music_source_settings') return {
          policy: { playback: {}, download: { spotidownloader: { enabled: true, priority: 0 } } },
          providers: [{ definition: { id: 'spotidownloader', source: null, windows: ['download'] } }],
        }
        if (command === 'download_spotify_reference' && args?.recordingId === 'fixture-track') return knownTrack
        if (command === 'download_import_file') {
          if (await Reflect.get(window, 'captureNativeRequest')(args)) return 'local-file:captured'
          return Promise.reject(new Error('DOWNLOAD_SPOTI_NO_FILE'))
        }
        return null
      },
    })
  }, track)
  await page.setViewportSize({ width: 800, height: 700 })
  await page.goto('/')
  await page.locator('#auth-username').fill('Listener')
  await page.locator('#auth-password').fill('synthetic fixture')
  await page.locator('#auth-password').press('Enter')
  await page.locator('#open-downloads').click()
  await page.getByRole('button', { name: 'Select audio source' }).click()
  await page.getByRole('tab', { name: 'SpotiDownloader' }).click()
  await expect(page.locator('#manual-spoti-url')).toHaveValue(track)
  await expect(page.locator('#confirm-manual-spoti')).toBeDisabled()
  expect(calls).toHaveLength(0)
  await page.locator('#manual-spoti-permission').check()
  await expect(page.getByRole('dialog').getByText('I have permission to save this track.')).toBeVisible()
  if (process.env.MEOWWAVE_UI_REVIEW_DIR) {
    await page.getByRole('dialog').screenshot({ path: `${process.env.MEOWWAVE_UI_REVIEW_DIR}/assisted-download.png` })
  }
  await page.locator('#confirm-manual-spoti').click()
  await expect(page.getByRole('dialog').getByRole('alert')).toHaveText('No complete MP3 came back from the download window. Try the Download MP3 button again.')
  await expect(page.locator('#confirm-manual-spoti')).toBeEnabled()
  await page.locator('#confirm-manual-spoti').click()
  await expect.poll(() => calls).toHaveLength(2)
  for (const call of calls) expect(call).toMatchObject({ spotifyUrl: track, allowSpotifySave: true, request: { recording_id: 'fixture-track' } })
  await expect(page.getByRole('dialog')).toHaveCount(0)
})
