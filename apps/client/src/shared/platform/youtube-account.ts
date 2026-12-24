import { invoke } from './invoke'

export interface YoutubeChannel {
  id: string
  title: string
}

export interface YoutubeAccountStatus {
  supported: boolean
  configured: boolean
  channel: YoutubeChannel | null
}

export function readYoutubeAccount() {
  return invoke<YoutubeAccountStatus>('youtube_account', { action: { kind: 'status' } })
}

export function connectYoutubeAccount() {
  return invoke<{ channel: YoutubeChannel }>('youtube_account', { action: { kind: 'connect' } })
}

export function cancelYoutubeAccount() {
  return invoke<void>('youtube_account', { action: { kind: 'cancel' } })
}

export function disconnectYoutubeAccount() {
  return invoke<void>('youtube_account', { action: { kind: 'disconnect' } })
}
