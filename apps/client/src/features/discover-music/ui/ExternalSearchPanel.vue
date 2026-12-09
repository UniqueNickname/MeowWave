<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, ExternalPublication, ExternalTrack, MusicProvider, MusicSearchProvider } from '../../../shared/platform'
import { Play, Search } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { lookupMusicSources, publishExternalRecording, searchMusic } from '../../../shared/platform'
import { UiButton, UiField, UiPanel } from '../../../shared/ui'

const props = defineProps<{ query: string; audioBusy: boolean }>()
const emit = defineEmits<{ play: [track: ExternalTrack]; saved: []; matches: [recordings: CatalogTrack[]] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const results = ref<ExternalTrack[]>([])
const loading = ref(false)
const searched = ref(false)
const error = ref<keyof Messages>()
const publishing = ref(false)
const publicationError = ref(false)
const selected = ref<ExternalTrack>()
const title = ref('')
const artist = ref('')
const version = ref('unknown')
const saved = ref<Record<string, CatalogTrack>>({})
const lookupFailed = ref(false)
const origins = ref<Record<string, MusicSearchProvider>>({})
const failedSources = ref<MusicSearchProvider[]>([])
const providerLabels: Record<MusicSearchProvider, string> = { youtube: 'YouTube', youtube_music: 'YouTube Music', soundcloud: 'SoundCloud' }
const sourceKey = (track: ExternalTrack) => `${track.provider}:${track.external_id}`
const originLabel = (track: ExternalTrack) => providerLabels[origins.value[sourceKey(track)] ?? track.provider]
const visibleResults = computed(() => results.value.filter(track => !saved.value[sourceKey(track)]))
const matchedCount = computed(() => results.value.length - visibleResults.value.length)

function publishMatches() {
  emit('matches', [...new Map(Object.values(saved.value).map(recording => [recording.id, recording])).values()])
}
let retry: { body: string; id: string } | undefined
let generation = 0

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

watch(() => props.query, () => {
  generation++
  results.value = []
  searched.value = false
  loading.value = false
  selected.value = undefined
  saved.value = {}
  lookupFailed.value = false
  origins.value = {}
  failedSources.value = []
  publishMatches()
  publicationError.value = false
  error.value = undefined
})
onScopeDispose(() => { generation++ })

async function search(mode: MusicSearchProvider | 'all') {
  const request = ++generation
  const query = props.query
  loading.value = true
  error.value = undefined
  results.value = []
  searched.value = false
  selected.value = undefined
  saved.value = {}
  lookupFailed.value = false
  origins.value = {}
  failedSources.value = []
  publishMatches()
  // The native discovery service permits only one process at a time.
  // Prefer music results when both surfaces return the very same video ID.
  const providers: MusicSearchProvider[] = mode === 'all' ? ['youtube_music', 'youtube', 'soundcloud'] : [mode]
  const unique = new Map<string, ExternalTrack>()
  let successes = 0
  let lastError: unknown
  try {
    for (const provider of providers) {
      try {
        const tracks = await searchMusic(provider, query)
        if (request !== generation) return
        successes++
        for (const track of tracks) {
          const key = sourceKey(track)
          if (unique.has(key)) continue
          unique.set(key, track)
          origins.value[key] = provider
        }
      } catch (reason) {
        if (request !== generation) return
        lastError = reason
        failedSources.value.push(provider)
      }
    }
    if (!successes) throw lastError
    const groups = new Map<MusicProvider, string[]>()
    for (const track of unique.values()) {
      const ids = groups.get(track.provider) ?? []
      ids.push(track.external_id)
      groups.set(track.provider, ids)
    }
    for (const [provider, ids] of groups) {
      try {
        const matches = await lookupMusicSources(provider, ids)
        if (request !== generation) return
        for (const match of matches) saved.value[`${provider}:${match.external_key}`] = match.recording
      } catch {
        if (request !== generation) return
        lookupFailed.value = true
      }
    }
    publishMatches()
    results.value = [...unique.values()]
    searched.value = true
  } catch (reason) {
    if (request === generation) {
      error.value = reason === 'PROVIDER_UNAVAILABLE' ? 'musicProviderMissing'
        : reason === 'PROVIDER_TIMEOUT' ? 'musicProviderTimeout'
          : reason === 'DISCOVERY_BUSY' ? 'musicProviderBusy' : 'musicSearchFailed'
    }
  } finally {
    if (request === generation) loading.value = false
  }
}
</script>

<template>
  <UiPanel id="external-search" :class="$style.panel" :aria-busy="loading">
    <h2>{{ t('musicExternalSearch') }}</h2>
    <div :class="$style['search-actions']">
      <UiButton id="search-youtube-music" :disabled="loading || publishing" @click="search('youtube_music')">
        <Search :size="18" aria-hidden="true" />
        {{ t('musicSearchYoutubeMusic') }}
      </UiButton>
      <UiButton id="search-youtube" :disabled="loading || publishing" @click="search('youtube')">
        <Search :size="18" aria-hidden="true" />
        {{ t('musicSearchYoutube') }}
      </UiButton>
      <UiButton id="search-soundcloud" :disabled="loading || publishing" @click="search('soundcloud')">
        <Search :size="18" aria-hidden="true" />
        {{ t('musicSearchSoundCloud') }}
      </UiButton>
      <UiButton id="search-all-music" :disabled="loading || publishing" @click="search('all')">
        {{ t('musicSearchAll') }}
      </UiButton>
    </div>
    <p v-if="loading" role="status">
      {{ t('catalogLoading') }}
    </p>
    <p v-if="error" role="alert">
      {{ t(error) }}
    </p>
    <p v-else-if="searched && !results.length" role="status">
      {{ t('catalogNoMatches') }}
    </p>
    <p v-if="searched && failedSources.length" role="status">
      {{ t('musicPartialSearch', { providers: failedSources.map(provider => providerLabels[provider]).join(', ') }) }}
    </p>
    <p v-if="lookupFailed" role="status">
      {{ t('musicMatchUnavailable') }}
    </p>
    <p v-if="matchedCount" role="status">
      {{ t('musicMatchedCount', { count: matchedCount }) }}
    </p>
    <template v-if="visibleResults.length">
      <p>{{ t('musicTemporaryNotice') }}</p>
      <ul :class="$style.results">
        <li v-for="track in visibleResults" :key="sourceKey(track)">
          <div :class="$style.track">
            <strong>{{ track.title }}</strong>
            <span>{{ track.channel ? `${track.channel} · ${originLabel(track)}` : originLabel(track) }}</span>
          </div>
          <UiButton
            variant="ghost"
            :disabled="audioBusy"
            :aria-label="t('musicPlayExternal', { title: track.title, provider: originLabel(track) })"
            @click="emit('play', track)"
          >
            <Play :size="18" aria-hidden="true" />
            {{ t('audioPlay') }}
          </UiButton>
          <UiButton variant="ghost" :disabled="publishing" :aria-label="t('musicPublishTrack', { title: track.title })" @click="select(track)">
            {{ t('musicPublish') }}
          </UiButton>
        </li>
      </ul>
      <form v-if="selected" id="publish-external-recording" :class="$style.form" @submit.prevent="publish">
        <p>{{ t('musicMetadataNotice') }}</p>
        <UiField id="external-title" v-model="title" :label="t('musicTrackTitle')" :max-length="300" :disabled="publishing" required />
        <UiField id="external-artist" v-model="artist" :label="t('catalogArtist')" :max-length="128" :disabled="publishing" required />
        <label for="external-version">{{ t('musicVersion') }}</label>
        <select id="external-version" v-model="version" :disabled="publishing">
          <option value="unknown">
            {{ t('musicVersionUnknown') }}
          </option>
          <option value="original">
            {{ t('musicVersionOriginal') }}
          </option>
          <option value="live">
            {{ t('catalogVersionLive') }}
          </option>
          <option value="remix">
            {{ t('catalogVersionRemix') }}
          </option>
          <option value="acoustic">
            {{ t('catalogVersionAcoustic') }}
          </option>
        </select>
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
  </UiPanel>
</template>

<style module lang="scss">
.panel {
  display: grid;
  gap: var(--space-sm);
  margin-block-start: var(--space-md);
}

.search-actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.form {
  display: grid;
  gap: var(--space-sm);
}

.results {
  margin: 0;
  padding: 0;
  list-style: none;
}

.results li {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  justify-content: space-between;
  gap: var(--space-sm);
  padding-block: var(--space-sm);
  border-block-start: 1px solid var(--color-panel-border);
}

.track {
  display: grid;
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.track span {
  color: var(--color-text-secondary);
}
</style>
