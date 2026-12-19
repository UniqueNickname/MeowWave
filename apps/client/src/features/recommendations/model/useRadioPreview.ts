import type { RadioLaunchSeed, RecommendationStream } from '../../../shared/platform/recommendations'
import type { RadioView } from './useRadioPlayback'
import { computed, onScopeDispose, shallowRef } from 'vue'
import { playbackTrackKey } from '../../../entities/playback-queue'
import { prepareDiscoveryRadioArtist, startRecommendationRadio } from '../../../shared/platform/recommendations'
import { recommendationTracks } from './tracks'

export interface RadioPreviewSelection {
  batch: RecommendationStream
  index?: number
  shuffled?: boolean
  available?: ReadonlySet<string>
}

export function useRadioPreview() {
  interface Request { kind: RadioLaunchSeed; id: string; title?: string; prepare?: () => Promise<string> }
  const state = shallowRef<{ request: Request; view: RadioView; batch?: RecommendationStream }>()
  let generation = 0
  onScopeDispose(() => { generation++ })
  async function open(kind: RadioLaunchSeed, id: string, title?: string, prepare?: () => Promise<string>) {
    const token = ++generation
    const request = { kind, id, title, prepare }
    const view: RadioView = { seedKind: kind, seedId: id || undefined, title, status: 'starting', played: [], upcoming: [] }
    state.value = { request, view }
    try {
      const seedId = prepare ? await prepare() : kind === 'discovery_artist' ? await prepareDiscoveryRadioArtist(id) : id
      if (token !== generation) return
      view.seedId = prepare ? seedId : id
      state.value = { request, view: { ...view } }
      const batch = await startRecommendationRadio(kind === 'discovery_artist' ? 'artist' : kind, seedId, crypto.randomUUID())
      if (token !== generation) return
      const rows = recommendationTracks(batch.items).map(track => ({ id: playbackTrackKey(track), track }))
      state.value = { request, batch, view: { ...view, status: 'ready', fixedSnapshot: true, snapshot: {
        rows, revision: batch.snapshot_revision ?? batch.revision, target: batch.target_size ?? rows.length,
        updatedAt: batch.snapshot_updated_at, cached: batch.cached === true, stationId: batch.station_id,
      } } }
    } catch {
      if (token === generation) state.value = { request, view: { ...view, status: 'error' } }
    }
  }
  function retry() {
    const request = state.value?.request
    if (request) void open(request.kind, request.id, request.title, request.prepare)
  }
  return { view: computed(() => state.value?.view), batch: computed(() => state.value?.batch), open, retry }
}
