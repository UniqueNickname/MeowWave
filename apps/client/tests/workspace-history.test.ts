import { describe, expect, it, vi } from 'vitest'
import { createMemoryHistory } from 'vue-router'
import { catalogLocation, createWorkspaceRouter, playlistLocation, readCatalogRoute, routeSection } from '../src/pages/workspace/model/workspaceRouter'

describe('workspace router', () => {
  it('uses the same navigation history for sections, search and collections', async () => {
    const router = createWorkspaceRouter(createMemoryHistory())
    await router.push('/')
    await router.push(catalogLocation({ kind: 'search', query: 'music & sound', filter: 'release' }))
    const search = router.currentRoute.value.fullPath
    expect(readCatalogRoute(router.currentRoute.value)).toEqual({ kind: 'search', query: 'music & sound', filter: 'release' })
    await router.push(playlistLocation('playlist-one'))
    expect(router.currentRoute.value.path).toBe('/playlist/playlist-one')
    await router.push({ name: 'settings' })
    expect(routeSection(router.currentRoute.value)).toBe('settings')
    router.back()
    await vi.waitFor(() => expect(router.currentRoute.value.name).toBe('playlist'))
    router.back()
    await vi.waitFor(() => expect(router.currentRoute.value.fullPath).toBe(search))
    router.forward()
    await vi.waitFor(() => expect(router.currentRoute.value.name).toBe('playlist'))
    await router.push({ name: 'liked' })
    router.forward()
    expect(router.currentRoute.value.name).toBe('liked')
  })

  it('preserves album artist identities across back navigation without serializing artwork', async () => {
    const router = createWorkspaceRouter(createMemoryHistory())
    const artistCredits = [
      { id: 'local-artist', name: 'Local Band', artwork: 'data:image/webp;base64,private' },
      { id: 'second-artist', name: 'Guest Artist', discovery_id: '123' },
    ]
    await router.push(catalogLocation({ kind: 'release', id: 'album', title: 'Album', artistCredits }))
    expect(router.currentRoute.value.fullPath).not.toContain('private')
    await router.push(catalogLocation({ kind: 'artist', id: 'local-artist', title: 'Local Band' }))
    router.back()
    await vi.waitFor(() => expect(router.currentRoute.value.name).toBe('release'))
    expect(readCatalogRoute(router.currentRoute.value)).toMatchObject({
      kind: 'release',
      artistCredits: [
        { id: 'local-artist', name: 'Local Band' },
        { id: 'second-artist', name: 'Guest Artist', discovery_id: '123' },
      ],
    })
  })

  it('preserves metadata but never serializes artwork into the address', async () => {
    const router = createWorkspaceRouter(createMemoryHistory())
    await router.push(catalogLocation({ kind: 'discovery', scope: 'release', id: 'a/b', title: 'A & B', artwork: 'data:image/webp;base64,private' }))
    expect(router.currentRoute.value.fullPath).not.toContain('private')
    expect(readCatalogRoute(router.currentRoute.value)).toEqual({ kind: 'discovery', scope: 'release', id: 'a/b', title: 'A & B' })
    await router.push('/account')
    expect(routeSection(router.currentRoute.value)).toBe('account')
  })
})
