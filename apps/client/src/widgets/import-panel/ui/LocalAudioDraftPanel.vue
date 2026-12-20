<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogEntry, ScanRow } from '../../../shared/platform'
import type { LocalAudioDraft } from '../../../shared/platform/local-audio-draft'
import { computed, onScopeDispose, ref, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { readCatalogPage } from '../../../shared/platform'
import { draftTitle } from '../../../shared/platform/local-audio-draft'
import { UiButton, UiDisclosure, UiField } from '../../../shared/ui'

const props = defineProps<{ row: ScanRow }>()
const emit = defineEmits<{ draft: [value: LocalAudioDraft] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const fieldId = useId()
const tags = computed(() => props.row.tags)
const albumQuery = ref(tags.value?.album ?? '')
const artist = ref(tags.value?.artists[0] ?? '')
const releases = ref<Extract<CatalogEntry, { kind: 'release' }>['release'][]>([])
const status = ref<'idle' | 'loading' | 'found' | 'error'>('idle')
let pending: AbortController | undefined
onScopeDispose(() => pending?.abort())
async function searchAlbums() {
  const query = draftTitle(albumQuery.value).slice(0, 200)
  if (!query) return
  pending?.abort()
  const request = new AbortController()
  pending = request
  status.value = 'loading'
  releases.value = []
  try {
    const page = await readCatalogPage({ kind: 'search', query, filter: 'release' }, null, false, request.signal)
    if (request.signal.aborted) return
    releases.value = page.items.flatMap(entry => entry.kind === 'release' ? [entry.release] : []).slice(0, 8)
    status.value = 'found'
  } catch {
    if (!request.signal.aborted) status.value = 'error'
  }
}

function openRecording(releaseId: string) {
  const title = draftTitle(tags.value?.title)
  const durationMs = tags.value?.duration_ms
  if (title && durationMs) emit('draft', { kind: 'recording', title, releaseId, durationMs })
}
</script>

<template>
  <UiDisclosure compact :label="t('localAudioMatch.proposal')">
    <p>{{ t('localAudioMatch.proposalHint') }}</p>
    <div :class="$style.fields">
      <UiField :id="`${fieldId}-artist`" v-model="artist" :label="t('catalogArtist')" :max-length="300" />
      <UiButton variant="ghost" :disabled="!draftTitle(artist)" @click="$emit('draft', { kind: 'artist', title: draftTitle(artist) })">
        {{ t('artistEditor.create') }}
      </UiButton>
      <UiField :id="`${fieldId}-album`" v-model="albumQuery" :label="t('trackListAlbum')" :max-length="300" />
      <div :class="$style.actions">
        <UiButton variant="ghost" :disabled="!draftTitle(albumQuery)" @click="$emit('draft', { kind: 'album', title: draftTitle(albumQuery) })">
          {{ t('albumEditor.create') }}
        </UiButton>
        <UiButton variant="ghost" :disabled="!albumQuery.trim() || status === 'loading'" @click="searchAlbums">
          {{ t('localAudioMatch.findAlbum') }}
        </UiButton>
      </div>
      <p v-if="status === 'error'" role="alert">
        {{ t('localAudioMatch.error') }}
      </p>
      <p v-if="status === 'found' && !releases.length" role="status">
        {{ t('localAudioMatch.noAlbum') }}
      </p>
      <div v-if="releases.length" :class="$style.fields" :aria-label="t('localAudioMatch.chooseAlbum')">
        <strong>{{ t('localAudioMatch.chooseAlbum') }}</strong>
        <UiButton v-for="release in releases" :key="release.id" variant="ghost" @click="openRecording(release.id)">
          {{ [release.title, release.artists.map(credit => credit.name).join(', '), release.release_date?.slice(0, 4)].filter(Boolean).join(' · ') }}
        </UiButton>
      </div>
    </div>
  </UiDisclosure>
</template>

<style module lang="scss">
.fields {
  display: grid;
  gap: var(--space-xs);
}

.fields > button {
  justify-self: start;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}
</style>
