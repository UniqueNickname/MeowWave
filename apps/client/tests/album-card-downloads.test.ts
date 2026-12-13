import type { DiscoveryResult, DownloadItem } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, expect, it, onTestFinished, vi } from 'vitest'
import { createApp, h, nextTick, ref } from 'vue'
import { CatalogMediaCard, provideReleaseDownloadInventory, ReleaseDownloadCard } from '../src/entities/catalog-entry'
import { createAppI18n } from '../src/shared/i18n'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

beforeEach(() => { vi.mocked(invoke).mockReset() })

const artist = { id: '12', name: 'Band', artwork: null }
const album = { id: '34', title: 'Release', artist, artwork: null }
const track = (id: string) => ({ id, title: id, artist, album, duration_ms: 1000, explicit: false })
const downloaded = (id: string): DownloadItem => ({
  recording_id: `local-${id}`, discovery_track_id: id, discovery_album_id: album.id,
  title: id, size_bytes: 4096, duration_ms: 1000, artist: artist.name, album: album.title,
})
const page = (ids: string[], next: number | null, partial = false): DiscoveryResult => ({
  artists: [artist], albums: [album], tracks: ids.map(track), next_offset: next, partial,
})

function mountCards(items: DownloadItem[]) {
  const inventory = ref(items)
  const scope = ref('profile')
  const root = document.createElement('div')
  const app = createApp({
    setup() {
      provideReleaseDownloadInventory(() => scope.value, () => inventory.value)
      return () => h('div', [
        h(ReleaseDownloadCard, { target: { discoveryId: album.id, title: album.title, artists: [artist.name] } }),
        h(ReleaseDownloadCard, { target: { discoveryId: 'other', title: 'Other', artists: ['Other Band'] } }),
      ])
    },
  })
  app.use(createAppI18n('en'))
  app.mount(root)
  onTestFinished(() => app.unmount())
  return { inventory, scope, status: () => root.querySelector('[data-release-download-status]'), root }
}

it('shows only verified local downloads and reacts to completion and removal without refetching membership', async () => {
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') {
      return (args as { request: { offset: number } }).request.offset === 0 ? page(['1'], 1) : page(['2'], null)
    }
    return null
  })
  const { inventory, status, root } = mountCards([])
  await nextTick()
  expect(status()).toBeNull()
  expect(invoke).not.toHaveBeenCalled()
  inventory.value = [downloaded('1')]
  await vi.waitFor(() => expect(status()?.getAttribute('title')).toBe('Downloaded 1/2'))
  expect(status()?.getAttribute('data-release-download-status')).toBe('partial')
  inventory.value = [downloaded('1'), downloaded('2')]
  await nextTick()
  expect(status()?.getAttribute('data-release-download-status')).toBe('complete')
  expect(status()?.getAttribute('title')).toBe('Album fully downloaded')
  expect(root.querySelectorAll('[data-release-download-status]')).toHaveLength(1)
  inventory.value = []
  await nextTick()
  expect(status()).toBeNull()
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'catalog_discovery')).toHaveLength(2)
})

it('never shows complete for a partial provider response', async () => {
  vi.mocked(invoke).mockImplementation(async () => page(['1'], null, true))
  const { status } = mountCards([{ ...downloaded('1'), discovery_album_id: undefined }])
  await vi.waitFor(() => expect(status()?.getAttribute('data-release-download-status')).toBe('partial'))
  expect(status()?.getAttribute('title')).toBe('Downloaded: 1')
})

it('matches canonical recording IDs and aliases in catalog release cards', async () => {
  const inventory = ref<DownloadItem[]>([
    { ...downloaded('1'), recording_id: 'canonical-one', discovery_track_id: undefined },
    { ...downloaded('2'), discovery_track_id: undefined, identity_keys: ['discovery:2'] },
  ])
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === 'catalog_page') return {
      items: [
        { kind: 'recording', recording: { id: 'canonical-one' } },
        { kind: 'recording', recording: { id: 'canonical-two', metadata: { discovery_id: '2' } } },
      ],
      next_cursor: null,
    }
    return null
  })
  const root = document.createElement('div')
  const app = createApp({
    setup() {
      provideReleaseDownloadInventory(() => 'profile', () => inventory.value)
      return () => h(CatalogMediaCard, {
        entry: { kind: 'release', release: { id: 'canonical-album', title: album.title, artists: [{ id: artist.id, name: artist.name }] } },
      })
    },
  })
  app.use(createAppI18n('en'))
  app.mount(root)
  onTestFinished(() => app.unmount())
  const status = () => root.querySelector('[data-release-download-status]')
  await vi.waitFor(() => expect(status()?.getAttribute('data-release-download-status')).toBe('complete'))
  inventory.value = inventory.value.slice(0, 1)
  await nextTick()
  expect(status()?.getAttribute('title')).toBe('Downloaded 1/2')
})


it('does not request every album by the same artist on discography navigation', async () => {
  vi.mocked(invoke).mockImplementation(async () => page(['1'], null))
  const root = document.createElement('div')
  const app = createApp({
    setup() {
      provideReleaseDownloadInventory(() => 'profile', () => [downloaded('1')])
      return () => h('div', [
        h(ReleaseDownloadCard, { target: { discoveryId: album.id, title: album.title, artists: [artist.name] } }),
        ...Array.from({ length: 30 }, (_, index) => h(ReleaseDownloadCard, {
          target: { discoveryId: String(100 + index), title: 'Other album', artists: [artist.name] },
        })),
      ])
    },
  })
  app.use(createAppI18n('en'))
  app.mount(root)
  onTestFinished(() => app.unmount())
  await vi.waitFor(() => expect(root.querySelector('[data-release-download-status]')?.getAttribute('data-release-download-status')).toBe('complete'))
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'catalog_discovery')).toHaveLength(1)
})
