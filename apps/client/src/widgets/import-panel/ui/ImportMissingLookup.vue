<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ImportPreviewResult, MetadataCandidate } from '../../../shared/platform'
import { computed, onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { importMetadataRelease, searchMetadata } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

type PreviewItem = ImportPreviewResult['preview']['items'][number]
const props = defineProps<{
  item: PreviewItem
  album?: string
  disabled?: boolean
}>()
const emit = defineEmits<{ imported: []; busy: [value: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const matches = ref<MetadataCandidate[]>([])
const busy = ref(false)
const searched = ref(false)
const failed = ref(false)
let active = true
onScopeDispose(() => { active = false })

function normalize(value: string) {
  return value.normalize('NFKC').trim().toLowerCase()
}

const canSearch = computed(() => Boolean(props.item.payload.title && props.item.payload.artists?.length))
const choices = computed(() => {
  const preferred = props.album ? normalize(props.album) : ''
  return [...new Map(matches.value.flatMap(recording => recording.releases.filter(release => !release.status || release.status === 'Official').map(release => ({
    ...release,
    recording: recording.title,
    artists: recording['artist-credit'].map(credit => credit.name).join(', '),
    length: recording.length,
  }))).map(release => [release.id, release])).values()]
    .sort((a, b) => Number(normalize(b.title) === preferred) - Number(normalize(a.title) === preferred))
    .slice(0, 10)
})

async function lookup(force = false) {
  const title = props.item.payload.title
  const artists = props.item.payload.artists ?? []
  if (busy.value || (!force && props.disabled) || !title || !artists.length)
    return false
  busy.value = true
  emit('busy', true)
  failed.value = false
  searched.value = false
  matches.value = []
  try {
    const result = await searchMetadata(title, 'recording', artists[0])
    if (!active)
      return
    if (result.stale)
      throw new Error('Stale MusicBrainz response')
    matches.value = (result.data?.recordings ?? []).filter((candidate) => {
      const credits = new Set(candidate['artist-credit'].flatMap(credit => [credit.name, credit.artist?.name ?? '']).map(normalize))
      const wanted = props.item.payload.duration_ms
      const length = candidate.length
      return normalize(candidate.title) === normalize(title)
        && artists.every(artist => credits.has(normalize(artist)))
        && (!wanted || !length || Math.abs(wanted - length) <= Math.max(5000, length / 10))
    })
    searched.value = true
    return true
  }
  catch {
    if (active)
      failed.value = true
    return false
  }
  finally {
    busy.value = false
    emit('busy', false)
  }
}

async function openRelease(id: string) {
  if (busy.value || props.disabled)
    return
  busy.value = true
  emit('busy', true)
  failed.value = false
  try {
    await importMetadataRelease(id)
    if (active)
      emit('imported')
  }
  catch {
    if (active)
      failed.value = true
  }
  finally {
    busy.value = false
    emit('busy', false)
  }
}

defineExpose({ lookup, canAutoSearch: () => canSearch.value && !searched.value && !failed.value })

function duration(ms?: number | null) {
  if (!ms)
    return '—'
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <article :class="$style.row">
    <strong>{{ item.payload.title }} — {{ item.payload.artists?.join(', ') }}</strong>
    <p v-if="album">{{ t('importColumnAlbum') }}: {{ album }}</p>
    <UiButton v-if="canSearch" variant="soft" :disabled="disabled || busy" @click="lookup()">
      {{ t(busy ? 'importWorking' : 'importSearchMusicBrainz') }}
    </UiButton>
    <p v-if="!canSearch">{{ t('importExternalNeedsArtist') }}</p>
    <p v-if="failed" role="alert">{{ t('importExternalFailed') }}</p>
    <p v-else-if="searched && !choices.length">{{ t('importExternalNoMatch') }}</p>
    <div v-for="choice in choices" :key="choice.id" :class="$style.choice">
      <strong>{{ choice.title }}</strong>
      <p>{{ choice.recording }} — {{ choice.artists }} · {{ duration(choice.length) }}</p>
      <UiButton :disabled="disabled || busy" @click="openRelease(choice.id)">
        {{ t('importOfficialReleaseAndRetry') }}
      </UiButton>
    </div>
  </article>
</template>

<style module lang="scss">
.row, .choice {
  display: grid;
  gap: var(--space-xs);
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
}

.row p, .choice p {
  margin: 0;
  overflow-wrap: anywhere;
}
</style>
