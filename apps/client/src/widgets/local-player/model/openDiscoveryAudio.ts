import type { AudioSnapshot, DiscoveryTrack } from '../../../shared/platform'
import { resolveDiscoveryTrack } from '../../../features/discover-music'
import { openExternalAudio } from '../../../shared/platform'

// Resolve one selected recording only. This never changes catalog navigation.
export async function openDiscoveryAudio(track: DiscoveryTrack, isCurrent: () => boolean): Promise<AudioSnapshot | null> {
  let snapshot: AudioSnapshot | null = null
  const success = await resolveDiscoveryTrack(track, async candidate => {
    const next = await openExternalAudio(candidate)
    if (!isCurrent() || !next?.title || next.error || next.state === 'error') return false
    snapshot = next
    return true
  }, isCurrent)
  return success ? snapshot : null
}
