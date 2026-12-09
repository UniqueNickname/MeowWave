<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, ExternalPublication, ExternalTrack } from '../../../shared/platform'
import { Play, Search } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { lookupMusicSources, publishExternalRecording, searchMusic } from '../../../shared/platform'
import { UiButton, UiField, UiPanel } from '../../../shared/ui'

const props = defineProps<{ query: string; audioBusy: boolean }>()
const emit = defineEmits<{ play: [track: ExternalTrack, authorized: boolean]; saved: []; matches: [recordings: CatalogTrack[]] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const results = ref<ExternalTrack[]>([])
const loading = ref(false)
const searched = ref(false)
const authorized = ref(false)
const error = ref<keyof Messages>()
const publishing = ref(false)
const publicationError = ref(false)
const selected = ref<ExternalTrack>()
const title = ref('')
const artist = ref('')
const version = ref('unknown')
const saved = ref<Record<string, CatalogTrack>>({})
const lookupFailed = ref(false)
const visibleResults = computed(() => results.value.filter(track => !saved.value[track.external_id]))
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
    saved.value[track.external_id] = recording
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
  authorized.value = false
  selected.value = undefined
  saved.value = {}
  lookupFailed.value = false
  publishMatches()
  publicationError.value = false
  error.value = undefined
})
onScopeDispose(() => { generation++ })

async function search() {
  const request = ++generation
  loading.value = true
  error.value = undefined
  results.value = []
  searched.value = false
  authorized.value = false
  selected.value = undefined
  saved.value = {}
  lookupFailed.value = false
  publishMatches()
  try {
    const tracks = await searchMusic('youtube', props.query)
    if (request !== generation) return
    const unique = [...new Map(tracks.map(track => [track.external_id, track])).values()]
    if (unique.length) {
      try {
        const matches = await lookupMusicSources('youtube', unique.map(track => track.external_id))
        if (request !== generation) return
        saved.value = Object.fromEntries(matches.map(match => [match.external_key, match.recording]))
        publishMatches()
      } catch {
        if (request !== generation) return
        lookupFailed.value = true
      }
    }
    results.value = unique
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
    <UiButton id="search-youtube" :disabled="loading || publishing" @click="search">
      <Search :size="18" aria-hidden="true" />
      {{ t('musicSearchYoutube') }}
    </UiButton>
    <p v-if="loading" role="status">
      {{ t('catalogLoading') }}
    </p>
    <p v-if="error" role="alert">
      {{ t(error) }}
    </p>
    <p v-else-if="searched && !results.length" role="status">
      {{ t('catalogNoMatches') }}
    </p>
    <p v-if="lookupFailed" role="status">
      {{ t('musicMatchUnavailable') }}
    </p>
    <p v-if="matchedCount" role="status">
      {{ t('musicMatchedCount', { count: matchedCount }) }}
    </p>
    <template v-if="visibleResults.length">
      <label :class="$style.permission">
        <input id="external-audio-permission" v-model="authorized" type="checkbox">
        {{ t('musicPermissionRequired') }}
      </label>
      <p>{{ t('musicTemporaryNotice') }}</p>
      <ul :class="$style.results">
        <li v-for="track in visibleResults" :key="track.external_id">
          <div :class="$style.track">
            <strong>{{ track.title }}</strong>
            <span>{{ track.channel ?? 'YouTube' }}</span>
          </div>
          <UiButton
            variant="ghost"
            :disabled="!authorized || audioBusy"
            :aria-label="t('musicPlayExternal', { title: track.title })"
            @click="emit('play', track, authorized)"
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
          <option value="unknown">{{ t('musicVersionUnknown') }}</option>
          <option value="original">{{ t('musicVersionOriginal') }}</option>
          <option value="live">{{ t('catalogVersionLive') }}</option>
          <option value="remix">{{ t('catalogVersionRemix') }}</option>
          <option value="acoustic">{{ t('catalogVersionAcoustic') }}</option>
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

.form {
  display: grid;
  gap: var(--space-sm);
}

.permission {
  display: flex;
  align-items: flex-start;
  gap: var(--space-xs);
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
