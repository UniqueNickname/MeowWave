<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ImportPreviewResult, MusicSearchProvider } from '../../../shared/platform'
import type { BlockedProviders, MissingChoice } from '../model/missingLookup'
import { computed, onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { checkMusicSource, importMetadataRelease, publishExternalRecording } from '../../../shared/platform'
import { importDiscoveryRecording } from '../../../shared/platform/discovery'
import { UiButton } from '../../../shared/ui'
import { lookupMissingTrack } from '../model/missingLookup'

type PreviewItem = ImportPreviewResult['preview']['items'][number]
const props = defineProps<{
  item: PreviewItem
  album?: string
  disabled?: boolean
}>()
const emit = defineEmits<{ imported: []; busy: [value: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const choices = ref<MissingChoice[]>([])
const busy = ref(false)
const searched = ref(false)
const partial = ref(false)
const failed = ref(false)
let active = true
let blockedProviders: BlockedProviders = new Set()
const searchedAudioProviders = new Set<MusicSearchProvider>()
const rejectedAudioIds = new Set<string>()
onScopeDispose(() => { active = false })

const canSearch = computed(() => Boolean(props.item.payload.title && props.item.payload.artists?.length))

async function lookup(blocked: BlockedProviders, current: () => boolean) {
  if (busy.value || !canSearch.value || !active) return
  busy.value = true
  try {
    blockedProviders = blocked
    searchedAudioProviders.clear()
    rejectedAudioIds.clear()
    const result = await lookupMissingTrack(props.item.payload, props.album, blocked, () => active && current(), { searchedAudioProviders })
    if (!active || !current()) return
    choices.value = result.choices
    partial.value = result.partial
    searched.value = true
  }
  finally {
    busy.value = false
  }
}

async function selectChoice(choice: MissingChoice) {
  if (busy.value || props.disabled) return
  busy.value = true
  emit('busy', true)
  failed.value = false
  try {
    if (choice.kind === 'release') {
      await importMetadataRelease(choice.id)
    } else if (choice.kind === 'discovery') {
      await importDiscoveryRecording(choice.id)
    } else if (choice.source) {
      const available = await checkMusicSource(choice.source).catch(() => false)
      if (!active) return
      if (!available) {
        rejectedAudioIds.add(choice.id)
        choices.value = choices.value.filter(item => item.id !== choice.id || item.kind !== choice.kind)
        if (!choices.value.length) {
          const next = await lookupMissingTrack(props.item.payload, props.album, blockedProviders, () => active, { audioOnly: true, searchedAudioProviders, rejectedAudioIds })
          if (!active) return
          choices.value = next.choices
          partial.value = partial.value || next.partial
        }
        failed.value = true
        return
      }
      await publishExternalRecording({
        title: choice.title,
        artists: choice.artists,
        duration_ms: choice.length ?? undefined,
        version_kind: 'unknown',
        source: { provider: choice.source.provider, external_key: choice.source.external_id },
      }, crypto.randomUUID())
    }
    if (active) emit('imported')
  }
  catch {
    if (active) failed.value = true
  }
  finally {
    busy.value = false
    emit('busy', false)
  }
}

defineExpose({ lookup, canAutoSearch: () => canSearch.value && !searched.value })

function duration(ms?: number | null) {
  if (!ms) return '—'
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <article :class="$style.row">
    <strong>{{ item.payload.title }} — {{ item.payload.artists?.join(', ') }}</strong>
    <p v-if="album">{{ t('importColumnAlbum') }}: {{ album }}</p>
    <p v-if="!canSearch">{{ t('importExternalNeedsArtist') }}</p>
    <p v-else-if="busy" role="status">{{ t('importWorking') }}</p>
    <p v-else-if="!searched">{{ t('importLookupPending') }}</p>
    <p v-if="partial" role="status">{{ t('importLookupPartial') }}</p>
    <p v-if="failed" role="alert">{{ t('importExternalFailed') }}</p>
    <p v-else-if="searched && !choices.length && !partial">{{ t('importExternalNoMatch') }}</p>
    <div v-for="choice in choices" :key="`${choice.kind}:${choice.id}`" :class="$style.choice">
      <strong>{{ choice.title }}</strong>
      <p>{{ choice.artists.join(', ') }} · {{ duration(choice.length) }}</p>
      <p v-if="choice.album">{{ t('importColumnAlbum') }}: {{ choice.album }}</p>
      <UiButton :disabled="disabled || busy" @click="selectChoice(choice)">
        {{ t('importSelectFoundTrack') }}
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
