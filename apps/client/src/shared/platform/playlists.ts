import { invoke } from '@tauri-apps/api/core'
import type { components } from '@meowwave/api-client'

export type Playlist = components['schemas']['Playlist']

interface PlaylistPage {
  items: Playlist[]
  next_cursor: string | null
}

export function readPlaylists(cursor: string | null): Promise<PlaylistPage> {
  return invoke('playlist_page', { cursor })
}

export function createPlaylist(input: { id: string; title: string }, operationId: string): Promise<Playlist> {
  return invoke('playlist_create', { input, operationId })
}
