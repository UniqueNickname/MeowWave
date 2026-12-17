import { expect, test } from '@playwright/test'

const cases = [
  { name: 'the archive scan is pending', slowRegistry: false, slowPreview: false },
  { name: 'the main registry still has only two files', slowRegistry: true, slowPreview: false },
  { name: 'only the album has verified all four files', slowRegistry: true, slowPreview: true },
]

for (const { name, slowRegistry, slowPreview } of cases) {
  test(`all album downloads stay discoverable when ${name}`, async ({ page }) => {
    const tracks = Array.from({ length: 4 }, (_, index) => ({
      id: `24056e49-0a2a-46a8-9302-6af96144cc3${index}`,
      title: `Handoff track ${index + 1}`,
      artists: [{ id: 'handoff-artist', name: 'Fixture Artist' }],
      duration_ms: 90_000,
      version_kind: 'master',
    }))
    const profile = {
      id: 'b6f128db-af80-46c9-b3c1-8c72dd31bb30',
      username: 'Listener',
      role: 'user',
      status: 'active',
      version: 1,
    }
    let committed = false
    let fullScans = 0
    await page.exposeFunction('handoffCommitted', () => committed)
    await page.exposeFunction('handoffFullScan', () => { fullScans++ })
    await page.addInitScript(({ profile, tracks, slowRegistry, slowPreview }) => {
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(command: string, args?: Record<string, unknown>) {
          if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (command === 'auth_connect') return profile
          if (command === 'playlist_page') return { items: [], next_cursor: null }
          if (command === 'catalog_page') {
            const view = args?.view as { kind: string; filter?: string }
            if (view.kind === 'release') {
              return { items: tracks.map(recording => ({ kind: 'recording', recording })), next_cursor: null }
            }
            if (view.filter === 'release') return {
              items: [{ kind: 'release', release: { id: 'handoff-album', title: 'Handoff Album', artists: tracks[0]!.artists } }],
              next_cursor: null,
            }
            return { items: [], next_cursor: null }
          }
          if (command === 'followed_artists') return []
          if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (command === 'download_status' || command === 'download_queue' || command === 'download_inventory_snapshot') {
            const saved = await Reflect.get(window, 'handoffCommitted')()
            const revision = saved ? 'committed' : 'initial'
            const items = (saved ? tracks : slowRegistry ? tracks.slice(0, 2) : []).map(track => ({
              recording_id: track.id, asset_id: `asset-${track.id}`, title: track.title, artist: 'Fixture Artist',
              album: 'Handoff Album', size_bytes: 4096, duration_ms: track.duration_ms, saved_at: 1700000000,
            }))
            if (command === 'download_status') return null
            // Three tracks finish between polls and never have distinct job rows.
            if (command === 'download_queue') return saved ? [] : (slowRegistry ? tracks.slice(2) : tracks.slice(0, 1)).map(track => ({
              operation_id: `op-${track.id}`, recording_id: track.id, title: track.title, phase: 'queued', error: null,
            }))
            if (args?.reconcile) {
              await Reflect.get(window, 'handoffFullScan')()
              return new Promise(() => {})
            }
            if (Array.isArray(args?.recordingIds)) {
              const wanted = new Set(args.recordingIds)
              return { revision, items: items.filter(item => wanted.has(item.recording_id)) }
            }
            if (slowRegistry && saved && (!args?.preview || slowPreview)) return new Promise(() => {})
            if (args?.knownRevision === revision) return { revision }
            return { revision, items, ...(args?.preview ? { preview_total: items.length } : {}) }
          }
          return null
        },
      })
    }, { profile, tracks, slowRegistry, slowPreview })

    async function openAlbum() {
      await page.locator('#catalog-query').fill('handoff')
      await page.locator('#catalog-query').press('Enter')
      await page.locator('[data-catalog-filter=release]').click()
      await page.locator('main button:has([title="Handoff Album"])').click()
    }

    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    await openAlbum()
    await expect(page.locator('main').getByText(tracks[0]!.title, { exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: /^Handoff track [1-4] downloaded$/ })).toHaveCount(slowRegistry ? 2 : 0)
    await page.locator('#open-downloads').click()
    await expect(page.locator('#download-queue-list li')).toHaveCount(slowRegistry ? 2 : 1)
    await expect(page.locator('#download-saved-list li')).toHaveCount(slowRegistry ? 2 : 0)

    committed = true
    if (slowPreview) {
      await page.getByRole('button', { name: 'Home', exact: true }).click()
      await openAlbum()
      await expect(page.getByRole('button', { name: /^Handoff track [1-4] downloaded$/ })).toHaveCount(4)
      await page.locator('#open-downloads').click()
    }
    const saved = page.locator('#download-saved-list li')
    await expect(saved).toHaveCount(4, { timeout: 4_000 })
    for (const track of tracks) {
      await expect(saved.filter({ hasText: track.title }).getByText('Ready', { exact: true })).toBeVisible()
    }
    await expect(page.locator('#download-queue-list li')).toHaveCount(0)
    expect(fullScans).toBe(1)

    await page.getByRole('button', { name: 'Home', exact: true }).click()
    await openAlbum()
    await expect(page.getByRole('button', { name: /^Handoff track [1-4] downloaded$/ })).toHaveCount(4)
    expect(fullScans).toBe(1)
  })
}
