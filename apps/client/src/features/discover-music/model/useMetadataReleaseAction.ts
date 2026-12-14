import type { CatalogDestination, CatalogTrack, MetadataCandidate } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { importMetadataRelease, readCatalogPage } from '../../../shared/platform'
import { sameMetadataRecording, selectMetadataRelease } from './unifiedCatalog'

export function useMetadataReleaseAction(
  revision: () => number,
  open: (destination: CatalogDestination) => void,
  play: (track: CatalogTrack) => void,
  onError: () => void,
) {
  const busy = ref(false)
  let generation = 0
  watch(revision, () => { generation++ })
  onScopeDispose(() => { generation++ })

  async function run(id: string, recording?: MetadataCandidate) {
    if (busy.value) return
    const attempt = generation
    busy.value = true
    try {
      const release = await importMetadataRelease(id)
      if (attempt !== generation) return
      const destination: CatalogDestination = {
        kind: 'release', id: release.id, title: release.title,
        groupId: release.type === 'album' ? release.group_id : undefined,
      }
      if (recording) {
        const page = await readCatalogPage(destination, null)
        if (attempt !== generation) return
        const candidates = page.items.flatMap(item => item.kind === 'recording' && sameMetadataRecording(recording, item.recording) ? [item.recording] : [])
        // Never start the wrong version if the imported release cannot prove a unique match.
        if (candidates.length === 1 && !page.next_cursor) {
          play(candidates[0]!)
          return
        }
      }
      open(destination)
    } catch {
      if (attempt === generation) onError()
    } finally {
      busy.value = false
    }
  }

  function playMetadata(recording: MetadataCandidate) {
    const release = selectMetadataRelease(recording)
    if (release) void run(release.id, recording)
  }

  function openRecordingRelease(recording: MetadataCandidate) {
    const release = selectMetadataRelease(recording)
    if (release) void run(release.id)
  }

  return { busy, openRelease: (id: string) => run(id), playMetadata, openRecordingRelease }
}
