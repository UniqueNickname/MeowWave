<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AudioReviewChoice, LocalAudioDraft, ScanRow } from '../../../shared/platform'
import type { ReviewCandidate } from '../model/importReview'
import type { AudioCandidate, AudioMatch } from '../model/localAudioMatching'
import { computed, onScopeDispose, ref, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { readCatalogSearchPage } from '../../../shared/platform'
import { UiButton, UiDisclosure, UiField } from '../../../shared/ui'
import { sameReleaseAudioSuggestion } from '../model/localAudioMatching'
import { canonicalAudioChoice, manualAudioCandidate, selectableAudioCandidate } from '../model/localAudioReview'
import ImportCandidateCard from './ImportCandidateCard.vue'
import LocalAudioDraftPanel from './LocalAudioDraftPanel.vue'

const props = defineProps<{ row: ScanRow; match?: AudioMatch; choice?: AudioReviewChoice | null; canPropose?: boolean; disabled?: boolean; rejected?: boolean }>()
const emit = defineEmits<{ draft: [value: LocalAudioDraft]; choose: [choice: AudioReviewChoice] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const base = useId()
const open = ref(false)
const found = ref<AudioCandidate[]>([])
const artist = ref(props.row.tags?.artists.join(', ') ?? '')
const album = ref(props.row.tags?.album ?? '')
const title = ref(props.row.tags?.title ?? '')
const status = ref<'idle' | 'loading' | 'complete' | 'error' | 'partial'>('idle')
let request: AbortController | undefined
onScopeDispose(() => request?.abort())
const candidates = computed(() => {
  const seen = new Set<string>()
  return [...found.value, ...(props.match?.candidates ?? [])].filter(candidate => {
    const key = `${candidate.kind}:${candidate.id}`
    if (seen.has(key)) return false
    seen.add(key)
    return true
  })
})

function card(candidate: AudioCandidate): ReviewCandidate {
  return { key: candidate.id, target: { kind: 'local', id: candidate.id },
    title: candidate.title, artists: candidate.artists, album: candidate.album, length: candidate.duration,
    version: candidate.version, downloaded: candidate.evidence === 'digest', selected: candidate.id === props.choice?.recording_id,
    matchesAlbum: false, count: 1 }
}

function available(candidate: AudioCandidate) {
  return selectableAudioCandidate(props.row, candidate)
    || ((found.value.includes(candidate) || sameReleaseAudioSuggestion(props.row, candidate)) && manualAudioCandidate(props.row, candidate))
}

function choose(candidate: AudioCandidate) {
  if (props.disabled || props.rejected || !available(candidate)) return
  const choice = canonicalAudioChoice(candidate)
  if (choice) emit('choose', choice)
}

function key(value: string) {
  return value.normalize('NFKC').toLowerCase().trim()
}

async function search() {
  if (props.disabled || props.rejected || !title.value.trim()) return
  request?.abort()
  const active = new AbortController()
  request = active
  const query = title.value.trim().slice(0, 200)
  const artistQuery = key(artist.value)
  const albumQuery = key(album.value)
  status.value = 'loading'
  found.value = []
  try {
    const result = await readCatalogSearchPage({ kind: 'search', filter: 'recording', query }, null, !navigator.onLine, active.signal)
    if (active.signal.aborted) return
    found.value = result.items.flatMap((entry): AudioCandidate[] => {
      if (entry.kind !== 'recording') return []
      const value = entry.recording
      const artists = value.artists.map(item => item.name)
      const album = value.metadata?.album_title
      if (artistQuery && !key(artists.join(', ')).includes(artistQuery)) return []
      if (albumQuery && !key(album ?? '').includes(albumQuery)) return []
      const candidate: AudioCandidate = { id: value.id, kind: 'canonical', title: value.title, artists, album,
        duration: value.duration_ms, version: value.version_kind, evidence: 'catalog' }
      return manualAudioCandidate(props.row, candidate) ? [candidate] : []
    }).slice(0, 10)
    status.value = result.cached || result.next_cursor ? 'partial' : 'complete'
  } catch {
    if (!active.signal.aborted) status.value = 'error'
  }
}
</script>

<template>
  <UiDisclosure
    compact :label="t('localAudioReview.chooseRecording')"
    @toggle="open = ($event.target as HTMLDetailsElement).open"
  >
    <template v-if="open">
      <div v-for="candidate in candidates" :key="`${candidate.kind}:${candidate.id}`" :class="$style.item">
        <ImportCandidateCard
          v-if="candidate.kind === 'canonical'"
          :candidate="card(candidate)" :disabled="!!disabled || !!rejected || !available(candidate)"
          @choose="choose(candidate)"
        />
        <p v-else>
          {{ [candidate.title, candidate.artists.join(', '), candidate.album].filter(Boolean).join(' · ') }}
        </p>
        <small v-if="!available(candidate)">
          {{ t(candidate.kind === 'canonical' ? 'localAudioReview.incompatible' : 'localAudioReview.notInLibrary') }}
        </small>
        <small v-else-if="!selectableAudioCandidate(row, candidate)">
          {{ t('localAudioReview.manualCheck') }}
        </small>
      </div>
      <form v-if="!rejected && !disabled" :class="$style.form" @submit.prevent="search">
        <UiField :id="`${base}-title`" v-model="title" :label="t('localAudioReview.trackTitle')" :max-length="200" />
        <UiField :id="`${base}-artist`" v-model="artist" :label="t('catalogArtist')" :max-length="200" />
        <UiField :id="`${base}-album`" v-model="album" :label="t('trackListAlbum')" :max-length="200" />
        <UiButton type="submit" variant="soft" :disabled="status === 'loading' || !title.trim()">
          {{ t('localAudioReview.findRecording') }}
        </UiButton>
      </form>
      <p v-if="status === 'error'" role="alert">
        {{ t('localAudioMatch.error') }}
      </p>
      <p v-else-if="status !== 'idle'" role="status">
        {{ t(`localAudioReview.lookup.${status}`, { count: found.length }) }}
      </p>
    </template>
  </UiDisclosure>
  <LocalAudioDraftPanel
    v-if="canPropose && !disabled && !rejected && !choice && row.tags && !match?.issue && (match?.state === 'unknown' || match?.state === 'insufficient')"
    :row="row" @draft="$emit('draft', $event)"
  />
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.form, .item {
  display: grid;
  min-inline-size: 0;
  gap: var(--space-xs);
}

.item p {
  margin: 0;
}

.item small {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.form button {
  justify-self: start;
}
</style>
