import type { DiscoveryTrack, DownloadItem } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, expect, it, onTestFinished, vi } from 'vitest'
import { createApp, h, nextTick, ref } from 'vue'
import { CatalogMediaCard, catalogReleaseMembers, discoveryReleaseMembers, provideReleaseDownloadInventory, ReleaseDownloadCard } from '../src/entities/catalog-entry'
import { createAppI18n } from '../src/shared/i18n'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

beforeEach(() => {
  localStorage.clear()
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockResolvedValue(null)
})

const artist = { id: '12', name: 'Band', artwork: null }
const album = { id: '34', title: 'Release', artist, artwork: null }
const track = (id: string): DiscoveryTrack => ({ id, title: id, artist, album, duration_ms: 1000, explicit: false })
const downloaded = (id: string): DownloadItem => ({
  recording_id: `local-${id}`, discovery_track_id: id, discovery_album_id: album.id,
  title: id, size_bytes: 4096, duration_ms: 1000, artist: artist.name, album: album.title,
})
const target = { discoveryId: album.id, title: album.title, artists: [artist.name] }
const membership = discoveryReleaseMembers([track('1'), track('2')])

function mountCards(items: DownloadItem[], seed = false) {
  const inventory = ref(items)
  const scope = ref('profile')
  const root = document.createElement('div')
  let store!: ReturnType<typeof provideReleaseDownloadInventory>
  const app = createApp({
    setup() {
      store = provideReleaseDownloadInventory(() => scope.value, () => inventory.value)
      if (seed) store.remember(target, membership)
      return () => h('div', [
        h(ReleaseDownloadCard, { target }),
        ...Array.from({ length: 30 }, (_, index) => h(ReleaseDownloadCard, {
          target: { discoveryId: String(100 + index), title: 'Other album', artists: [artist.name] },
        })),
      ])
    },
  })
  app.use(createAppI18n('en'))
  app.mount(root)
  onTestFinished(() => app.unmount())
  return { inventory, scope, store, status: () => root.querySelector('[data-release-download-status]'), root }
}

it('uses saved tracklists and reacts to completion and removal without any catalog requests', async () => {
  const { inventory, status, root } = mountCards([], true)
  expect(status()).toBeNull()
  inventory.value = [downloaded('1')]
  await nextTick()
  expect(status()?.getAttribute('title')).toBe('Downloaded 1/2')
  inventory.value = [downloaded('1'), downloaded('2')]
  await nextTick()
  expect(status()?.getAttribute('data-release-download-status')).toBe('complete')
  expect(status()?.getAttribute('title')).toBe('Album fully downloaded')
  expect(root.querySelectorAll('[data-release-download-status]')).toHaveLength(1)
  inventory.value = []
  await nextTick()
  expect(status()).toBeNull()
  expect(invoke).not.toHaveBeenCalled()
})

it('restores a saved full membership in a new store but never leaks it to another profile', async () => {
  mountCards([downloaded('1')], true)
  const { status, scope } = mountCards([downloaded('1'), downloaded('2')])
  expect(status()?.getAttribute('data-release-download-status')).toBe('complete')
  scope.value = 'other-profile'
  await nextTick()
  expect(status()?.getAttribute('data-release-download-status')).toBe('partial')
  expect(status()?.getAttribute('title')).toBe('Downloaded: 2')
  scope.value = 'profile'
  await nextTick()
  expect(status()?.getAttribute('data-release-download-status')).toBe('complete')
  expect(invoke).not.toHaveBeenCalled()
})

it('shows only a confirmed partial status when an old download has no full tracklist', () => {
  const { status, root } = mountCards([downloaded('1')])
  expect(status()?.getAttribute('data-release-download-status')).toBe('partial')
  expect(status()?.getAttribute('title')).toBe('Downloaded: 1')
  expect(root.querySelectorAll('[data-release-download-status]')).toHaveLength(1)
  expect(invoke).not.toHaveBeenCalled()
})

it('matches canonical recording IDs and aliases in catalog release cards', async () => {
  const inventory = ref<DownloadItem[]>([
    { ...downloaded('1'), recording_id: 'canonical-one', discovery_track_id: undefined },
    { ...downloaded('2'), discovery_track_id: undefined, identity_keys: ['discovery:2'] },
  ])
  const root = document.createElement('div')
  const app = createApp({
    setup() {
      const store = provideReleaseDownloadInventory(() => 'profile', () => inventory.value)
      store.remember({ catalogId: 'canonical-album' }, catalogReleaseMembers([
        { id: 'canonical-one', title: 'One', artists: [], version_kind: 'unknown' },
        { id: 'canonical-two', title: 'Two', artists: [], version_kind: 'unknown', metadata: { revision: 1, status: 'catalog', discovery_id: '2' } },
      ]))
      return () => h(CatalogMediaCard, {
        entry: { kind: 'release', release: { id: 'canonical-album', title: album.title, artists: [{ id: artist.id, name: artist.name }] } },
      })
    },
  })
  app.use(createAppI18n('en'))
  app.mount(root)
  onTestFinished(() => app.unmount())
  const status = () => root.querySelector('[data-release-download-status]')
  expect(status()?.getAttribute('data-release-download-status')).toBe('complete')
  inventory.value = inventory.value.slice(0, 1)
  await nextTick()
  expect(status()?.getAttribute('title')).toBe('Downloaded 1/2')
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'catalog_discovery' || command === 'catalog_page')).toHaveLength(0)
})
