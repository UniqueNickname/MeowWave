<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, DownloadItem, ExternalPublication, ExternalTrack, MusicProvider, MusicSearchProvider } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { Heart, ListPlus, Music2 } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PlaybackLikeButton, TrackMenuButton, trackMenuTarget } from '../../../entities/playback-queue'
import { lookupMusicSources, publishExternalRecording, requestExternalAction } from '../../../shared/platform'
import { isPendingDownload } from '../../../shared/platform/downloads'
import { notify, UiButton, UiField, UiIconButton, UiSelect, UiTrackList, UiTrackRow } from '../../../shared/ui'
import { discoveryErrorMessage } from '../model/discoveryErrors'
import { readDiscoverySourceOrder } from '../model/discoverySourceOrder'
import { exactRecordingQuery, explicitRecordingQuery, sameRecording } from '../model/recordingIdentity'
import { queueSearch, queueSourceCheck } from '../model/searchQueue'

const props = defineProps<{ query: string; revision: number; audioBusy: boolean; activeTrackKey?: string; playing?: boolean; downloadItems?: DownloadItem[]; queuedDownloads?: QueuedDownload[]; downloadBusy?: boolean; catalogEmpty: boolean; catalogLoading: boolean; catalogFailed: boolean; playlists?: { id: string; title: string }[] }>()
const emit = defineEmits<{ playContext: [tracks: PlaybackTrack[], index: number]; saved: []; removeDownload: [item: DownloadItem]; matches: [recordings: CatalogTrack[]] }>()
defineSlots<{
  'track-download': (props: { model: ReturnType<typeof downloadModel>; download: () => void }) => unknown
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const results = ref<ExternalTrack[]>([])
const loading = ref(false)
const searched = ref(false)
const error = ref<keyof Messages>()
const publishing = ref(false)
const publicationError = ref(false)
const actionStates = ref<Record<string, 'pending' | 'queued' | 'error'>>({})
const selected = ref<ExternalTrack>()
const title = ref('')
const artist = ref('')
const version = ref('unknown')
const versions = computed(() => [
  { value: 'unknown', label: t('musicVersionUnknown') },
  { value: 'original', label: t('musicVersionOriginal') },
  { value: 'live', label: t('catalogVersionLive') },
  { value: 'remix', label: t('catalogVersionRemix') },
  { value: 'acoustic', label: t('catalogVersionAcoustic') },
])
const saved = ref<Record<string, CatalogTrack>>({})
const lookupFailed = ref(false)
const origins = ref<Record<string, MusicSearchProvider>>({})
const failedSources = ref<MusicSearchProvider[]>([])
const providerLabels: Record<MusicSearchProvider, string> = { youtube: 'YouTube', youtube_music: 'YouTube Music', youtube_music_album: 'YouTube Music', soundcloud: 'SoundCloud', hitmos_fm: 'Hitmos.fm', bandcamp: 'Bandcamp', netease: 'NetEase Cloud Music', flacora: 'Flacora', monochrome: 'Monochrome' }
const sourceKey = (track: ExternalTrack) => `${track.provider}:${track.external_id}`
const originLabel = (track: ExternalTrack) => providerLabels[origins.value[sourceKey(track)] ?? track.provider]
const visibleResults = computed(() => results.value.filter(track => !saved.value[sourceKey(track)]))
const currentProvider = ref<MusicSearchProvider>()
const resultPageSize = 10
const moreAvailable = ref(false)
let resumeSearch: (() => void) | undefined

function continueSearch() {
  const resume = resumeSearch
  resumeSearch = undefined
  resume?.()
}

function duration(milliseconds: number) {
  const seconds = Math.floor(milliseconds / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

function play(index: number) {
  emit('playContext', visibleResults.value.map(track => ({ kind: 'external', track })), index)
}

function publishMatches() {
  emit('matches', [...new Map(Object.values(saved.value).map(recording => [recording.id, recording])).values()])
}
let retry: { body: string; id: string } | undefined
let generation = 0

function downloaded(track: ExternalTrack) {
  return props.downloadItems?.find(item => item.identity_keys?.includes(`external:${sourceKey(track)}`))
}

function pending(track: ExternalTrack) {
  return ['pending', 'queued'].includes(actionStates.value[`${sourceKey(track)}:download`] ?? '')
    || props.queuedDownloads?.some(item => isPendingDownload(item) && item.source_key === `external:${sourceKey(track)}`)
}

watch(() => props.queuedDownloads, (queue) => {
  if (!queue) return
  for (const [key, state] of Object.entries(actionStates.value)) {
    if (key.endsWith(':download') && state === 'queued') delete actionStates.value[key]
  }
})

function downloadModel(track: ExternalTrack) {
  const item = downloaded(track)
  return { title: track.title, downloaded: Boolean(item), audio: item?.file_details?.audio, downloading: pending(track),
    disabled: item ? props.audioBusy || props.downloadBusy : !track.duration_ms }
}

function download(track: ExternalTrack) {
  const item = downloaded(track)
  if (item) emit('removeDownload', item)
  else if (!pending(track)) void requestAction(track, 'download')
}

async function requestAction(track: ExternalTrack, action: 'like' | 'download') {
  const request = generation
  const key = `${sourceKey(track)}:${action}`
  actionStates.value[key] = 'pending'
  try {
    await requestExternalAction(track, action)
    if (request === generation) actionStates.value[key] = 'queued'
  } catch {
    if (request === generation) {
      actionStates.value[key] = 'error'
      notify.error(t('musicPublishFailed'))
    }
  }
}

function select(track: ExternalTrack) {
  selected.value = track
  title.value = track.title
  artist.value = ''
  version.value = 'unknown'
  publicationError.value = false
  retry = undefined
}

async function publish() {
  const track = selected.value
  if (!track || !title.value.trim() || !artist.value.trim() || publishing.value) return
  const request = generation
  const input: ExternalPublication = {
    title: title.value.trim(),
    artists: [artist.value.trim()],
    ...(track.duration_ms ? { duration_ms: track.duration_ms } : {}),
    version_kind: version.value,
    source: { provider: track.provider, external_key: track.external_id },
  }
  const body = JSON.stringify(input)
  if (retry?.body !== body) retry = { body, id: crypto.randomUUID() }
  publishing.value = true
  publicationError.value = false
  try {
    const recording = await publishExternalRecording(input, retry.id)
    if (request !== generation) return
    saved.value[sourceKey(track)] = recording
    selected.value = undefined
    publishMatches()
    emit('saved')
  } catch {
    if (request === generation) publicationError.value = true
  } finally {
    publishing.value = false
  }
}

onScopeDispose(() => {
  generation++
  continueSearch()
})

async function search() {
  const request = ++generation
  continueSearch()
  moreAvailable.value = false
  let pageLimit = resultPageSize
  const query = props.query.trim()
  const isCurrent = () => request === generation
  loading.value = true
  error.value = undefined
  results.value = []
  searched.value = false
  selected.value = undefined
  saved.value = {}
  actionStates.value = {}
  lookupFailed.value = false
  origins.value = {}
  failedSources.value = []
  publicationError.value = false
  publishMatches()
  const seen = new Set<string>()
  let exactOnly = explicitRecordingQuery(query)
  let successes = 0
  let lastError: unknown

  async function waitForMore() {
    if (results.value.length < pageLimit) return
    moreAvailable.value = true
    loading.value = false
    await new Promise<void>((resolve) => { resumeSearch = resolve })
    if (!isCurrent()) return
    moreAvailable.value = false
    loading.value = true
    pageLimit += resultPageSize
  }

  try {
    const order = await readDiscoverySourceOrder('playback')
    if (!isCurrent()) return
    // Hitmo is for matching a known recording, not open-ended audio browsing.
    const providers = order.passes.flatMap(pass => pass.providers ?? []).filter(provider => provider !== 'hitmos_fm')
    if (!providers.length) throw new Error('PROVIDER_UNAVAILABLE')
    for (const provider of providers) {
      if (!isCurrent()) return
      await waitForMore()
      if (!isCurrent()) return
      currentProvider.value = provider
      let tracks: ExternalTrack[] | undefined
      try {
        tracks = await queueSearch(provider, query, isCurrent)
      } catch (reason) {
        if (!isCurrent()) return
        lastError = reason
        failedSources.value.push(provider)
        continue
      }
      if (!isCurrent() || !tracks) return
      successes++
      const fresh = tracks.filter(track => {
        const key = sourceKey(track)
        if (seen.has(key)) return false
        seen.add(key)
        origins.value[key] = provider
        return true
      })
      const exact = fresh.filter(track => exactRecordingQuery(query, track))
      if (exact.length && !exactOnly) {
        exactOnly = true
        results.value = results.value.filter(track => exactRecordingQuery(query, track))
        saved.value = Object.fromEntries(results.value.flatMap(track => {
          const key = sourceKey(track)
          const recording = saved.value[key]
          return recording ? [[key, recording]] : []
        }))
        publishMatches()
      }
      const candidates = exactOnly ? exact : fresh
      const matchedSources: Record<string, CatalogTrack> = {}
      const groups = new Map<MusicProvider, string[]>()
      for (const track of candidates) {
        const ids = groups.get(track.provider) ?? []
        ids.push(track.external_id)
        groups.set(track.provider, ids)
      }
      // Match identities before displaying a batch so known recordings do not
      // briefly appear twice. Publish each completed batch, not only the last one.
      for (const [source, ids] of groups) {
        try {
          const matches = await lookupMusicSources(source, ids)
          if (!isCurrent()) return
          for (const match of matches) matchedSources[`${source}:${match.external_key}`] = match.recording
        } catch {
          if (!isCurrent()) return
          lookupFailed.value = true
        }
      }
      // For a known exact query, never probe unrelated songs as substitutes.
      for (const track of candidates) {
        if (!isCurrent()) return
        const key = sourceKey(track)
        const matched = matchedSources[key]
        const duplicate = results.value.find(previous => {
          const known = saved.value[sourceKey(previous)]
          // Never conflate two separately identified canonical recordings.
          if (matched && known) return matched.id === known.id
          return sameRecording(previous, track)
        })
        if (duplicate) continue
        await waitForMore()
        if (!isCurrent()) return
        let available = false
        try {
          available = await queueSourceCheck(track, isCurrent) === true
        } catch {
          // A failed probe is not a playable result. Continue with the next source.
        }
        if (!isCurrent()) return
        if (!available) continue
        if (matched) saved.value[key] = matched
        results.value.push(track)
        publishMatches()
        if (exactRecordingQuery(query, track)) {
          searched.value = true
          return
        }
      }
    }
    if (!successes) throw lastError
    searched.value = true
  } catch (reason) {
    if (isCurrent()) {
      error.value = discoveryErrorMessage(reason)
    }
  } finally {
    if (isCurrent()) {
      loading.value = false
      moreAvailable.value = false
      currentProvider.value = undefined
    }
  }
}

watch([() => props.query, () => props.revision], () => { void search() }, { immediate: true, flush: 'sync' })

</script>

<template>
  <section id="external-search" :class="$style.panel" :aria-busy="loading">
    <template v-if="visibleResults.length">
      <UiTrackList actions-width="11rem">
        <li v-for="(track, index) in visibleResults" :key="sourceKey(track)">
          <UiTrackRow
            :title="track.title" :position="index + 1" :active="activeTrackKey === `external:${sourceKey(track)}`" :playing="playing" :subtitle="track.channel ? `${track.channel} · ${originLabel(track)}` : originLabel(track)"
            :duration="track.duration_ms ? duration(track.duration_ms) : undefined"
            :disabled="audioBusy"
            :play-label="t('musicPlayExternal', { title: track.title, provider: originLabel(track) })"
            @play="play(index)"
          >
            <template #actions>
              <UiIconButton compact :disabled="publishing" :label="t('musicPublishTrack', { title: track.title })" @click="select(track)">
                <ListPlus :size="18" aria-hidden="true" />
              </UiIconButton>
              <slot
                name="track-download"
                :model="downloadModel(track)"
                :download="() => download(track)"
              />
              <PlaybackLikeButton :track="{ kind: 'external', track }">
                <UiIconButton
                  compact data-track-row-action="like" :label="t('trackLike', { title: track.title })"
                  :disabled="['pending', 'queued'].includes(actionStates[`${sourceKey(track)}:like`] ?? '')"
                  :pressed="actionStates[`${sourceKey(track)}:like`] === 'queued'"
                  :class="$style.like" @click="requestAction(track, 'like')"
                >
                  <Heart :size="18" aria-hidden="true" />
                </UiIconButton>
              </PlaybackLikeButton>
            </template>
            <template #menu>
              <TrackMenuButton :target="trackMenuTarget({ kind: 'external', track })" />
            </template>
          </UiTrackRow>
        </li>
      </UiTrackList>
      <form v-if="selected" id="publish-external-recording" :class="$style.form" @submit.prevent="publish">
        <p>{{ t('musicMetadataNotice') }}</p>
        <UiField id="external-title" v-model="title" :label="t('musicTrackTitle')" :max-length="300" :disabled="publishing" required />
        <UiField id="external-artist" v-model="artist" :label="t('catalogArtist')" :max-length="128" :disabled="publishing" required />
        <label for="external-version">{{ t('musicVersion') }}</label>
        <UiSelect id="external-version" v-model="version" :label="t('musicVersion')" :options="versions" :disabled="publishing" />
        <UiButton type="submit" :disabled="publishing || !title.trim() || !artist.trim()">
          {{ t('musicPublish') }}
        </UiButton>
        <UiButton :disabled="publishing" variant="ghost" @click="selected = undefined">
          {{ t('playlistCancel') }}
        </UiButton>
        <p v-if="publicationError" role="alert">
          {{ t('musicPublishFailed') }}
        </p>
      </form>
    </template>
    <UiButton v-if="moreAvailable" id="external-search-more" variant="ghost" @click="continueSearch">
      {{ t('musicSearchMore') }}
    </UiButton>
    <p v-if="loading && currentProvider" :class="$style.feedback" role="status">
      {{ t('musicSearchingProvider', { provider: providerLabels[currentProvider] }) }}
    </p>
    <p v-if="error" :class="$style.feedback" role="alert">
      {{ t(error) }}
    </p>
    <p v-else-if="searched && failedSources.length" :class="$style.feedback" role="status">
      {{ t('musicPartialSearch', { providers: failedSources.map(provider => providerLabels[provider]).join(', ') }) }}
    </p>
    <p v-if="lookupFailed" :class="$style.feedback" role="status">
      {{ t('musicMatchUnavailable') }}
    </p>
    <p v-if="searched && !failedSources.length && !results.length && catalogEmpty && !catalogLoading && !catalogFailed" :class="$style.empty" role="status">
      <Music2 :size="28" aria-hidden="true" />
      {{ t('catalogNoMatches') }}
    </p>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: grid;
  gap: var(--space-sm);
}

.feedback {
  margin: var(--space-sm);
  color: var(--color-text-secondary);
}

.empty {
  display: grid;
  justify-items: center;
  gap: var(--space-sm);
  padding: var(--space-xl);

  @include type.text-align-center;

  color: var(--color-text-secondary);
}

.form {
  display: grid;
  gap: var(--space-sm);
}

.like[aria-pressed='true'] svg {
  fill: currentcolor;
}
</style>
