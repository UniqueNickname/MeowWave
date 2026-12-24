import { invoke } from './invoke'
export const androidBackground = {
  read: (kind: 'recording' | 'release' | 'artist', id: string, localOnly = false) => invoke<{ result: { artwork: string } | null }>('android_background_read', { kind, id, localOnly }),
}
