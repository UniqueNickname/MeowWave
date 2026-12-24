import { expect, test } from '@playwright/test'

test('search skeletons match the selected result sections and artwork silhouettes', async ({ page }, info) => {
  let finishSearch!: () => void
  const gate = new Promise<void>((resolve) => { finishSearch = resolve })
  await page.exposeFunction('waitForSkeletonSearch', () => gate)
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
        if (command === 'metadata_search') return { data: { recordings: [] }, stale: false }
        if (command === 'catalog_discovery') {
          await Reflect.get(window, 'waitForSkeletonSearch')()
          const artist = { id: '123', name: 'Shape fixture artist', artwork: null }
          const album = { id: '456', title: 'Shape fixture album', artist, artwork: null, release_type: 'album' }
          const track = { id: '789', title: 'Shape fixture track', artist, album, duration_ms: 93000 }
          return { artists: [artist], albums: [album], tracks: [track], partial: false, next_offset: null }
        }
        return null
      },
    })
  })
  await page.setViewportSize({ width: 1360, height: 900 })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.goto('/')
  await page.locator('#auth-username').fill('Listener')
  await page.locator('#auth-password').fill('synthetic fixture')
  await page.locator('#auth-password').press('Enter')
  await page.locator('#catalog-query').fill('Shape fixture')
  await page.locator('#catalog-query').press('Enter')

  const skeleton = page.locator('[data-catalog-search-skeleton]')
  for (const [tab, artists, albums, songs] of [
    ['all', true, true, true],
    ['artist', true, false, false],
    ['release', false, true, false],
    ['recording', false, false, true],
    ['all', true, true, true],
  ] as const) {
    await page.locator(`[data-catalog-filter=${tab}]`).click()
    await expect(skeleton).toHaveAttribute('data-catalog-search-skeleton', tab)
    await expect(skeleton.locator('[data-media-slider-skeleton=artist]')).toHaveCount(Number(artists))
    await expect(skeleton.locator('[data-media-slider-skeleton=album]')).toHaveCount(Number(albums))
    await expect(skeleton.locator('[data-track-list-skeleton]')).toHaveCount(Number(songs))
    const shapes = await skeleton.locator('[data-artwork-skeleton]').evaluateAll(nodes => nodes.map(node => {
      const parent = node.parentElement!
      const a = node.getBoundingClientRect()
      const b = parent.getBoundingClientRect()
      const style = getComputedStyle(node)
      const outerStyle = getComputedStyle(parent)
      return {
        aligned: Math.abs(a.width - b.width) < 1 && Math.abs(a.height - b.height) < 1,
        sameRadius: style.borderRadius === outerStyle.borderRadius,
        transparent: outerStyle.backgroundColor === 'rgba(0, 0, 0, 0)',
      }
    }))
    expect(shapes.length).toBeGreaterThan(0)
    expect(shapes.every(shape => shape.aligned && shape.sameRadius && shape.transparent)).toBe(true)
    await page.screenshot({ path: info.outputPath(`search-${tab}-loading.png`) })
  }

  finishSearch()
  await expect(skeleton).toHaveCount(0)
  await expect(page.getByRole('button', { name: /^Shape fixture artist/ })).toBeVisible()
  await expect(page.getByRole('button', { name: /^Shape fixture album/ })).toBeVisible()
  await expect(page.getByText('Shape fixture track', { exact: true })).toBeVisible()
  await page.screenshot({ path: info.outputPath('search-all-ready.png') })
})
