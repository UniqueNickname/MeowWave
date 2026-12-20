import type { DiscoveryResult, DiscoveryTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { enter, mount, openCatalogLibrary, recording, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

function button(label: string) {
  return mount.querySelector<HTMLButtonElement>(`main button[aria-label="${label}"]`)
}

function audio(title: string) {
  return { title, state: 'playing', position_ms: 0, duration_ms: 180000, can_seek: true, volume: 0.6 }
}

it('queues individual discovery album tracks and plays a saved track during source search', async () => {
  const artist = { id: '123', name: 'Example Band', artwork: null }
  const album = { id: '456', title: 'Example Album', artist, artwork: null, release_date: '2021-03-19', release_type: 'album' }
  const first: DiscoveryTrack = { id: '789', title: 'First song', artist, album, duration_ms: 180000, explicit: false }
  const second = { ...first, id: '790', title: 'Second song' }
  const third = { ...first, id: '791', title: 'Saved song' }
  const catalog: DiscoveryResult = { artists: [artist], albums: [album], tracks: [first, second, third], partial: false, next_offset: null }
  const saved = { recording_id: 'saved-recording', title: third.title, size_bytes: 4096, duration_ms: 180000, discovery_track_id: third.id, artist: artist.name, album: album.title }
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const candidate = (track: DiscoveryTrack, external_id: string) => ({ provider: 'soundcloud', external_id, title: track.title, channel: artist.name, duration_ms: track.duration_ms })
  let finishSearch!: (tracks: unknown[]) => void
  const searching = new Promise<unknown[]>(resolve => { finishSearch = resolve })
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') return catalog
    if (command === 'download_list') return [saved]
    if (command === 'download_queue') return []
    if (command === 'search_music') {
      const { provider, query } = args as { provider: string; query: string }
      if (provider === 'soundcloud' && query.endsWith(first.title)) return searching
      if (provider === 'soundcloud' && query.endsWith(second.title)) return [candidate(second, '102')]
      return []
    }
    if (command === 'request_external_action') return null
    if (command === 'audio_open_managed' || command === 'audio_control') return audio(third.title)
    return fallback(command, args)
  })
  try {
    await signIn()
    enter('#catalog-query', artist.name)
    submit('#catalog-search')
    const albumButton = () => mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Example Album"])')
    await vi.waitFor(() => expect(albumButton()).not.toBeNull())
    albumButton()!.click()
    await vi.waitFor(() => expect(button('Download First song')?.disabled).toBe(false))
    await vi.waitFor(() => expect(button('Saved song downloaded')).not.toBeNull())
    button('Download First song')!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('search_music', { provider: 'soundcloud', operation: 'download', query: `${artist.name} ${first.title}`, expectedTitles: [first.title] }))
    await vi.waitFor(() => expect(button('Downloading First song')?.disabled).toBe(true))
    expect(button('Download Second song')?.disabled).toBe(false)
    button('Download Second song')!.click()
    await vi.waitFor(() => expect(button('Downloading Second song')?.disabled).toBe(true))
    expect(button('Play Saved song')?.disabled).toBe(false)
    button('Play Saved song')!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_managed', expect.objectContaining({ recordingId: saved.recording_id })))
    expect(invoke).not.toHaveBeenCalledWith('request_external_action', expect.anything())
  } finally {
    finishSearch([candidate(first, '101')])
  }
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('request_external_action', expect.objectContaining({ externalId: '101', action: 'download' })))
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('request_external_action', expect.objectContaining({ externalId: '102', action: 'download' })))
})

it('accepts a second catalog download and playback while the first native transfer is running', async () => {
  const second = { ...recording, recording: { ...recording.recording, id: 'second-recording', title: 'Second catalog song' } }
  const fallback = vi.mocked(invoke).getMockImplementation()!
  let finishTransfer!: () => void
  const transfer = new Promise<void>(resolve => { finishTransfer = resolve })
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_page') return { items: [recording, second], next_cursor: null }
    if (command === 'download_list' || command === 'download_queue') return []
    if (command === 'download_start') {
      if ((args as { recordingId: string }).recordingId === recording.recording.id) return transfer
      return undefined
    }
    if (command === 'audio_open_catalog_source' || command === 'audio_control') return audio(second.recording.title)
    return fallback(command, args)
  })
  try {
    await signIn()
    await openCatalogLibrary()
    await vi.waitFor(() => expect(button('Download Moonlit Signal')?.disabled).toBe(false))
    button('Download Moonlit Signal')!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_start', { recordingId: recording.recording.id }))
    expect(button('Download Second catalog song')?.disabled).toBe(false)
    button('Download Second catalog song')!.click()
    await vi.waitFor(() => expect(button('Downloading Second catalog song')?.disabled).toBe(true))
    expect(button('Play Second catalog song')?.disabled).toBe(false)
    button('Play Second catalog song')!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_catalog_source', expect.objectContaining({ recordingId: second.recording.id })))
    expect(invoke).not.toHaveBeenCalledWith('download_start', { recordingId: second.recording.id })
  } finally {
    finishTransfer()
  }
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_start', { recordingId: second.recording.id }))
})
