import { invoke } from '@tauri-apps/api/core'

export interface SoundCloudTrack {
  title: string
  uploader: string
  permalink: string
  duration_ms: number | null
}

export function searchSoundCloud(query: string): Promise<SoundCloudTrack[]> {
  return invoke('search_soundcloud', { query })
}

export function soundCloudWidgetUrl(permalink: string): string | undefined {
  try {
    const track = new URL(permalink)
    if (track.origin !== 'https://soundcloud.com' || track.username || track.password || track.search || track.hash || !/^\/[A-Za-z0-9_-]+\/[A-Za-z0-9_-]+$/.test(track.pathname)) return undefined
    const widget = new URL('https://w.soundcloud.com/player/')
    widget.searchParams.set('url', track.href)
    widget.searchParams.set('auto_play', 'false')
    widget.searchParams.set('download', 'false')
    widget.searchParams.set('show_user', 'true')
    return widget.href
  } catch {
    return undefined
  }
}
