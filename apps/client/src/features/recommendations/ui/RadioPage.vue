<script setup lang="ts">
import type { ContextItem } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, DownloadItem, Playlist } from '../../../shared/platform'
import type { RadioView } from '../model/useRadioPlayback'
import { Radio, Save } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { saveRadioPlaylist } from '../../../shared/platform/recommendations'
import { notify, UiButton, UiCollectionActions, UiIconButton, UiTrackList, UiTrackListSkeleton } from '../../../shared/ui'
import RadioHeader from './RadioHeader.vue'
import RadioTrackRow from './RadioTrackRow.vue'

const props = defineProps<{
  station?: RadioView; requestedTitle?: string; canStart?: boolean; playing?: boolean; waiting?: boolean; wave?: boolean
  downloads?: DownloadItem[]; downloaded?: ReadonlySet<string>; pending?: ReadonlySet<string>; offline?: boolean; profile?: string
  prioritizeDownloads?: (resolve: () => string[]) => void
}>()
const emit = defineEmits<{ home: []; stations: []; start: []; retry: []; play: [item: ContextItem]; replay: [shuffled: boolean, offline: boolean]; saved: [playlist: Playlist] }>()
defineSlots<{
  'collection-download': (props: { id: string; title: string; tracks: CatalogTrack[]; count: number; offline: boolean }) => unknown
  'track-download': (props: { track: CatalogTrack; state: { downloaded: boolean; pending: boolean; disabled: boolean } }) => unknown
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const desktop = computed(() => document.documentElement.hasAttribute('data-ambient-desktop') && !props.wave)
const snapshot = computed(() => props.station?.snapshot)
const offline = computed(() => props.offline || snapshot.value?.cached || false)
const title = computed(() => props.station?.title ?? props.requestedTitle ?? t('radioTitle'))
const recordings = computed(() => snapshot.value?.rows.flatMap(({ track }) => track.kind === 'catalog' ? [track.recording] : []) ?? [])
props.prioritizeDownloads?.(() => recordings.value.map(track => track.id))
const localCount = computed(() => recordings.value.filter(track => props.downloaded?.has(track.id)).length)
const playable = computed(() => offline.value ? localCount.value > 0 : recordings.value.length > 0)
const saving = ref(false)
const saved = ref(false)
let operationId: string | undefined
let generation = 0
onScopeDispose(() => { generation++ })
watch([() => props.profile, () => snapshot.value?.stationId, () => snapshot.value?.revision], () => {
  generation++
  operationId = undefined
  saving.value = false
  saved.value = false
}, { flush: 'sync' })

async function save() {
  const value = snapshot.value
  if (!value?.stationId || offline.value || saving.value || saved.value || !recordings.value.length) return
  const token = generation
  operationId ??= crypto.randomUUID()
  saving.value = true
  try {
    const playlist = await saveRadioPlaylist(value.stationId, value.revision, title.value.slice(0, 200), operationId)
    if (token !== generation) return
    saved.value = true
    notify.success(t('recommendationPlaylistSaved'))
    emit('saved', playlist)
  } catch {
    if (token === generation) notify.error(t('recommendationLoadError'))
  } finally {
    if (token === generation) saving.value = false
  }
}

function trackState(track: CatalogTrack) {
  return { downloaded: Boolean(props.downloaded?.has(track.id)), pending: Boolean(props.pending?.has(track.id)), disabled: offline.value }
}
function unavailable(item: ContextItem) {
  return offline.value && (item.track.kind !== 'catalog' || !props.downloaded?.has(item.track.recording.id))
}
function playFixed(item: ContextItem) {
  if (unavailable(item)) return
  if (offline.value && item.track.kind === 'catalog') {
    emit('play', { ...item, track: { ...item.track, localOnly: true, searchUnregistered: false } })
    return
  }
  emit('play', item)
}
const groups = computed(() => ([
  { label: 'radioUpcoming', rows: props.station?.upcoming ?? [] },
  { label: 'radioPlayed', rows: props.station?.played ?? [] },
] as const).filter(group => group.label === 'radioUpcoming' || group.rows.length > 0))
const endedLabel = computed(() => props.station?.seedKind === 'wave' ? 'recommendationWaveRestart' : !props.station?.fixedSnapshot
  ? 'radioFindMore'
  : props.station.played.length > 0 ? 'radioReplay' : 'radioRetry')
const downloads = computed(() => new Map(props.downloads?.map(item => [item.recording_id, item])))

function download(item: ContextItem) {
  return item.track.kind === 'catalog' ? downloads.value.get(item.track.recording.id) : undefined
}
</script>

<template>
  <RadioHeader :station="station" :requested-title="requestedTitle" :offline="offline" :wave="wave" :actions-target="desktop && snapshot ? 'radio-header-actions' : undefined">
    <template v-if="desktop" #actions>
      <UiButton id="radio-all-stations" :class="$style['all-stations']" variant="soft" @click="$emit('stations')">
        <Radio :size="20" aria-hidden="true" /> {{ t('radioAllStations') }}
      </UiButton>
    </template>
  </RadioHeader>
  <div id="radio-page" :class="[$style.page, { [$style.desktop]: desktop }]" :data-radio-desktop="desktop || undefined">
    <section v-if="snapshot" :aria-label="t('radioTracks')">
      <UiCollectionActions :header-target="desktop ? 'radio-header-actions' : undefined" :playable="playable" :busy="waiting" @play="$emit('replay', $event, offline)">
        <div v-if="recordings.length && $slots['collection-download']" :class="[$style.download, { [$style['download-last']]: desktop }]">
          <slot :id="`radio:${snapshot.stationId ?? station?.seedId}`" name="collection-download" :title="title" :tracks="recordings" :count="localCount" :offline="offline" />
        </div>
        <UiButton v-if="desktop && !offline && snapshot.stationId && recordings.length" data-recommendation-save variant="soft" :disabled="saving || saved" @click="save">
          <Save :size="20" aria-hidden="true" /> {{ t('recommendationSavePlaylist') }}
        </UiButton>
        <UiIconButton
          v-else-if="!offline && snapshot.stationId && recordings.length" :label="t('recommendationSavePlaylist')"
          :disabled="saving || saved" @click="save"
        >
          <Save :size="20" aria-hidden="true" />
        </UiIconButton>
      </UiCollectionActions>
      <h2 :class="{ [$style['heading-hidden']]: desktop && snapshot.rows.length }">
        {{ t('radioTracks') }}
      </h2>
      <p v-if="offline" role="status" :class="$style.empty">
        {{ t('radioSnapshotOffline', { count: localCount, total: recordings.length }) }}
      </p>
      <p v-else-if="recordings.length > 0 && recordings.length < snapshot.target" :class="$style.empty">
        {{ t('radioSnapshotPartial', { count: recordings.length, total: snapshot.target }) }}
      </p>
      <UiTrackList v-if="snapshot.rows.length" :hide-header="!desktop" :artist-column="desktop" :collection-heading="desktop ? t('radioTracks') : undefined">
        <li v-for="(item, position) in snapshot.rows" :key="item.id">
          <RadioTrackRow
            :item="item" :position="position + 1" :artist-column="desktop" :download="download(item)" :local-artwork-only="offline"
            :active="station?.current?.id === item.id" :playing="playing && !waiting"
            :disabled="unavailable(item) || waiting" @play="playFixed"
          >
            <template v-if="$slots['track-download']" #track-download="{ track }">
              <slot v-if="track.kind === 'catalog'" name="track-download" :track="track.recording" :state="trackState(track.recording)" />
            </template>
          </RadioTrackRow>
        </li>
      </UiTrackList>
      <p v-else :class="$style.empty" role="status">
        {{ t('recommendationEmptyCollection') }}
      </p>
    </section>
    <section v-else-if="station?.status === 'starting'" aria-busy="true" :aria-label="t(wave ? 'recommendationWaveLoading' : 'radioStarting')">
      <h2>{{ t(wave ? 'recommendationWaveTracks' : 'radioTracks') }}</h2>
      <p role="status" :class="$style.empty">
        {{ t(wave ? 'recommendationWaveLoading' : 'radioStarting') }}
      </p>
      <UiTrackListSkeleton hide-header />
    </section>
    <section v-else-if="station?.status === 'error' && !station.current" :aria-label="t('radioTracks')">
      <h2>{{ t('radioTracks') }}</h2>
      <p role="alert">
        {{ t('recommendationRadioError') }}
      </p>
      <UiButton variant="ghost" @click="$emit('retry')">
        {{ t('radioRetry') }}
      </UiButton>
    </section>
    <section v-else-if="wave && station?.status === 'ended' && !station.current" :class="$style.now">
      <p role="status">
        {{ t('recommendationWaveEnded') }}
      </p>
      <UiButton v-if="!offline" variant="ghost" @click="$emit('retry')">
        {{ t('recommendationWaveRestart') }}
      </UiButton>
    </section>
    <template v-else-if="station && station.status !== 'idle'">
      <section :class="$style.now" :aria-label="t('radioNowPlaying')">
        <h2>{{ t('radioNowPlaying') }}</h2>
        <UiTrackList v-if="station.current" hide-header actions-width="6rem">
          <li>
            <RadioTrackRow
              :item="station.current" :download="download(station.current)"
              active :playing="playing && !waiting" :disabled="waiting" @play="$emit('play', $event)"
            />
          </li>
        </UiTrackList>
        <div v-if="(station.status === 'ended' || station.status === 'error') && (station.seedKind !== 'wave' || !offline)" :class="$style.controls">
          <UiButton variant="ghost" @click="$emit('retry')">
            {{ t(station.status === 'ended' ? endedLabel : 'radioRetry') }}
          </UiButton>
        </div>
      </section>
      <section v-for="group in groups" :key="group.label">
        <h2>
          {{ t(group.label) }}
        </h2>
        <UiTrackList v-if="group.rows.length" hide-header actions-width="6rem">
          <li v-for="(item, position) in group.rows" :key="item.id">
            <RadioTrackRow
              :item="item" :download="download(item)" :position="position + 1"
              @play="$emit('play', $event)"
            />
          </li>
        </UiTrackList>
        <p v-else :class="$style.empty">
          {{ t('radioNoUpcoming') }}
        </p>
      </section>
    </template>
    <section v-else :class="$style.now">
      <p>{{ requestedTitle || t('radioIdle') }}</p>
      <UiButton v-if="canStart" @click="$emit('start')">
        {{ t(wave ? 'recommendationWaveStart' : 'recommendationOpenRadio') }}
      </UiButton>
      <UiButton variant="ghost" @click="$emit('home')">
        {{ t('home') }}
      </UiButton>
    </section>
  </div>
</template>

<style module lang="scss">
@use 'recommendation-list' as recommendation;

.download {
  display: contents;
}

.download-last {
  display: flex;
  order: 1;
}

.all-stations {
  min-inline-size: 212px;
}

.page {
  padding: var(--space-md);
  min-inline-size: 0;
  display: grid;
  gap: var(--space-lg);
}

.page h2 {
  margin-block: 0 var(--space-sm);
}

.now {
  background: var(--color-elevated);
  border-radius: var(--radius-panel);
  padding: var(--space-md);
}

.controls {
  align-items: center;
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.controls:not(:empty) {
  margin-top: var(--space-sm);
}

.empty {
  color: var(--color-text-muted);
}

@media (width > 46rem) {
  .page.desktop {
    @include recommendation.panel;
  }

  .heading-hidden {
    position: absolute;
    inline-size: 1px;
    block-size: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }
}
</style>
