import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { useDownloadInventory } from '../../../features/manage-downloads'
import type { CatalogTrack, DownloadItem, ExternalTrack } from '../../../shared/platform'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useTrackMetadata } from '../../../entities/catalog-entry'
import { requestExternalAction } from '../../../shared/platform'
import { readDiscoveryRecording, readPlayerRecording } from '../../../shared/platform/catalog'
import { isPendingDownload } from '../../../shared/platform/downloads'

export function usePlayerTrackActions(
  inventory: ReturnType<typeof useDownloadInventory>,
  catalog: () => CatalogTrack | undefined,
  key: () => string | undefined,
  libraryRevision: () => number = () => 0,
) {
  const entry = ref<PlaybackTrack>()
  const source = ref<ExternalTrack>()
  const resolved = ref<CatalogTrack>()
  const submitting = ref<'like' | 'download'>()
  const likedPending = ref(false)
  const downloadPending = ref(false)
  const saved = computed(() => inventory.downloadItems.value.find(item =>
    item.recording_id === catalog()?.id || item.recording_id === resolved.value?.id
    || key() === `catalog:${item.recording_id}` || item.identity_keys?.includes(key() ?? '')
    || (entry.value?.kind === 'discovery' && item.discovery_track_id === entry.value.track.id)
    || (source.value && item.identity_keys?.includes(`external:${source.value.provider}:${source.value.external_id}`))))
  const recording = useTrackMetadata(() => resolved.value ?? catalog())
  const id = computed(() => saved.value?.recording_id ?? recording.value?.id ?? (key()?.startsWith('catalog:') ? key()?.slice(8) : undefined))
  const downloaded = computed(() => Boolean(saved.value || (id.value && inventory.downloadedIds.value.has(id.value))))
  const queued = computed(() => inventory.queuedDownloads.value.some(item => isPendingDownload(item) && (
    (id.value && item.recording_id === id.value)
    || (source.value && item.source_key === `external:${source.value.provider}:${source.value.external_id}`)
    || (entry.value?.kind === 'discovery' && item.discovery_id === entry.value.track.id))))
  const downloading = computed(() => submitting.value === 'download' || downloadPending.value || queued.value
    || Boolean(id.value && inventory.pendingIds.value.has(id.value)))
  let revision = 0
  let readAttempt = 0

  function clear() {
    revision++
    entry.value = undefined
    source.value = undefined
    resolved.value = undefined
    submitting.value = undefined
    likedPending.value = false
    downloadPending.value = false
  }

  async function refresh() {
    if (!key()) return
    const recordingId = id.value
    const exact = source.value
    const discovery = entry.value?.kind === 'discovery' ? entry.value.track.id : undefined
    if (!recordingId && !exact && !discovery) return
    const current = revision
    const attempt = ++readAttempt
    const match = (!recordingId && discovery ? await readDiscoveryRecording(discovery).catch(() => null) : null)
      ?? (recordingId || exact ? await readPlayerRecording(recordingId, exact).catch(() => null) : null)
    if (current === revision && attempt === readAttempt && match) {
      resolved.value = match
      if (match.like?.active) likedPending.value = false
    }
  }

  watch([key, source, entry, libraryRevision], () => { void refresh() })
  watch(() => inventory.downloadItems.value, () => {
    if (downloaded.value || queued.value) downloadPending.value = false
    void refresh()
  })
  watch(() => inventory.queuedDownloads.value, () => {
    downloadPending.value = false
  })
  onScopeDispose(clear)

  async function submit(action: 'like' | 'download') {
    const track = source.value
    const selected = entry.value
    if (!track || submitting.value) return
    const current = revision
    submitting.value = action
    try {
      await requestExternalAction(track, action, selected?.kind === 'discovery' ? {
        title: selected.track.title,
        artist: selected.track.artist.name,
        discovery_id: selected.track.id,
        artist_id: selected.track.artist.id,
        album_id: selected.track.album?.id ?? null,
        album: selected.track.album?.title ?? null,
        artwork_url: selected.track.album?.artwork ?? null,
        artist_artwork_url: selected.track.artist.artwork ?? null,
      } : undefined)
      if (current !== revision) return
      if (action === 'like') likedPending.value = true
      else downloadPending.value = true
      void inventory.refresh()
      void refresh()
    } finally {
      if (current === revision) submitting.value = undefined
    }
  }

  function select(track: PlaybackTrack) {
    entry.value = track
    if (track.kind === 'external') source.value = track.track
  }

  function removal(title: string): Pick<DownloadItem, 'recording_id' | 'title'> | undefined {
    return id.value ? { recording_id: id.value, title: saved.value?.title ?? title } : undefined
  }

  return { entry, source, recording, id, saved, downloaded, downloading, likedPending, submitting, clear, select, submit, removal }
}
