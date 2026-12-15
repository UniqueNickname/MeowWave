import type { DiscoveryResult, DiscoveryTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { notify } from '../src/shared/ui'
import { enter, mount, openCatalogLibrary, openTrackMenu, recording, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const artist = { id: '1', name: 'Example Band', artwork: null }
const tracks: DiscoveryTrack[] = ['First Song', 'Second Song', 'Third Song'].map((title, index) => ({
  id: String(index + 10), title, artist, album: null, duration_ms: 180000, explicit: false,
}))
const catalog: DiscoveryResult = { artists: [artist], albums: [], tracks, partial: false, next_offset: null }
const audio = (title: string, state = 'playing') => ({ title, state, position_ms: 0, duration_ms: 180000, can_seek: true, volume: 0.6 })

async function click(selector: string) {
  await vi.waitFor(() => {
    const button = mount.querySelector<HTMLButtonElement>(selector)
    expect(button?.disabled).toBe(false)
    button!.click()
  })
}

function playerTitle(title: string) {
  return vi.waitFor(() => {
    expect(mount.querySelector('#local-player')?.textContent).toContain(title)
    expect(mount.querySelector<HTMLButtonElement>('#local-player [aria-label="Pause"]')?.disabled).toBe(false)
  })
}

const next = '#local-player [aria-label="Next track"]'
const previous = '#local-player [aria-label="Previous track"]'

describe('playback from visible results', () => {
  it('uses the original discovery list across navigation and automatic advance, not the manual queue', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let current = ''
    let ended = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null }
      if (command === 'catalog_discovery') return catalog
      if (command === 'search_music') {
        const { query, provider } = args as { query: string; provider: string }
        return tracks.filter(track => query === `${artist.name} ${track.title}`).map(track => ({
          provider, external_id: track.id, title: track.title, channel: artist.name, duration_ms: 180000,
        }))
      }
      if (command === 'audio_open_external') {
        current = tracks.find(track => track.id === (args as { externalId: string }).externalId)!.title
        ended = false
        return audio(current)
      }
      if (command === 'audio_control') return audio(current, ended ? 'ended' : 'playing')
      return fallback(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    await openTrackMenu(recording.recording.title)
    await click('main [aria-label="Add Moonlit Signal to queue"]')
    enter('#catalog-query', artist.name)
    submit('#catalog-search')
    await click('#catalog-discovery [aria-label="Play First Song"]')
    await playerTitle('First Song')
    // Contributor details for the playing recording are allowed; the original
    // search/list must not be reloaded when advancing playback.
    const searches = () => vi.mocked(invoke).mock.calls.filter(([name, args]) =>
      name === 'catalog_discovery' && !(args as { request?: { scope?: string; id?: string } })?.request?.id).length
    const initialSearches = searches()
    await click(next)
    await playerTitle('Second Song')
    expect((mount.querySelector('#catalog-query') as HTMLInputElement).value).toBe(artist.name)
    expect(searches()).toBe(initialSearches)
    expect(invoke).toHaveBeenCalledWith('catalog_discovery', { request: { scope: 'recording', id: tracks[1]!.id, offset: 0 } })
    expect(invoke).not.toHaveBeenCalledWith('audio_open_catalog_source', expect.anything())
    await click(previous)
    await playerTitle('First Song')
    await click('#open-settings')
    await click(next)
    await playerTitle('Second Song')
    ended = true
    await playerTitle('Third Song')
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(next)?.disabled).toBe(true))
  })

  it('keeps the query and list when a canonical recording has no audio', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const second = { ...recording, recording: { ...recording.recording, id: 'second', title: 'Second canonical track' } }
    const third = { ...recording, recording: { ...recording.recording, id: 'third', title: 'Third canonical track' } }
    let current = recording.recording.title
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording, second, third], next_cursor: null }
      if (command === 'audio_open_catalog_source') {
        const { recordingId } = args as { recordingId: string }
        if (recordingId === second.recording.id) throw new Error('EXTERNAL_SOURCE_MISSING')
        current = recordingId === third.recording.id ? third.recording.title : recording.recording.title
        return audio(current)
      }
      if (command === 'audio_control') return audio(current)
      return fallback(command, args)
    })
    const toast = vi.spyOn(notify, 'error').mockImplementation(() => {})
    try {
      await signIn()
      enter('#catalog-query', 'moon')
      submit('#catalog-search')
      await click('main [aria-label="Play Moonlit Signal"]')
      await playerTitle('Moonlit Signal')
      await click(next)
      await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_catalog_source', { recordingId: second.recording.id, searchUnregistered: true }))
      await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(next)?.disabled).toBe(false))
      expect((mount.querySelector('#catalog-query') as HTMLInputElement).value).toBe('moon')
      expect(mount.querySelector('#local-player')?.textContent).toContain(second.recording.title)
      await vi.waitFor(() => expect(mount.querySelector('#local-player [role="status"]')?.textContent).toContain('This recording has no supported external source. You can open a local file.'))
      await vi.waitFor(() => expect(toast).toHaveBeenCalledWith("This recording has no supported external source. You can open a local file."))
      expect(toast).toHaveBeenCalledTimes(1)
      await click(next)
      await playerTitle('Third canonical track')
      expect((mount.querySelector('#catalog-query') as HTMLInputElement).value).toBe('moon')
    } finally {
      toast.mockRestore()
    }
  })
})
