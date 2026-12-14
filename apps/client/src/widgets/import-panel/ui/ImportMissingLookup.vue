<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ImportPreviewResult } from '../../../shared/platform'
import type { ImportLookupRow } from '../model/importJobTypes'
import type { MissingChoice } from '../model/missingLookup'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'
import { groupMissingChoices } from '../model/missingLookup'

type PreviewItem = ImportPreviewResult['preview']['items'][number]
const props = defineProps<{
  item: PreviewItem
  album?: string
  row?: ImportLookupRow
  active?: boolean
  disabled?: boolean
}>()
defineEmits<{ choose: [choice: MissingChoice] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const groups = computed(() => groupMissingChoices(props.row?.choices ?? [], props.album, !props.row?.failed))
const albumMatches = computed(() => groups.value.filter(group => group.matchesAlbum).length)
const status = computed<keyof Messages>(() => {
  if (props.row?.recordingId) return props.row.automatic ? 'importJobAutomaticReady' : 'importJobReady'
  if (props.row?.pending) return props.active ? 'importJobResolving' : 'importJobChoiceQueued'
  if (props.active) return 'importWorking'
  if (!props.row) return 'importJobWaiting'
  return props.row.choices.length ? 'importJobNeedsChoice' : 'importJobNotFound'
})

function duration(ms?: number | null) {
  if (!ms) return '—'
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <article :class="$style.row">
    <div :class="$style.top">
      <div :class="$style.copy">
        <strong>{{ item.payload.title }}</strong>
        <span>{{ item.payload.artists?.join(', ') || '—' }} · {{ duration(item.payload.duration_ms) }}</span>
        <span v-if="album">{{ album }}</span>
      </div>
      <span :class="[$style.status, { [$style.ready]: row?.recordingId }]">{{ t(status) }}</span>
    </div>
    <p v-if="row?.partial">{{ t('importLookupPartial') }}</p>
    <p v-if="row?.failed" role="alert">{{ t('importExternalFailed') }}</p>
    <p v-if="row?.automatic && row.pending">{{ t('importJobAutomaticPending') }}</p>
    <details v-if="groups.length && !row?.recordingId && !row?.pending" :class="$style.options" :open="groups.length === 1 || albumMatches === 1">
      <summary>{{ t('importJobAlternative', { count: groups.length }) }}</summary>
      <div v-for="group in groups" :key="`${group.choice.kind}:${group.choice.id}`" :class="$style.choice">
        <div :class="$style.copy">
          <strong>{{ group.choice.album || group.choice.title }} · {{ duration(group.choice.length) }}</strong>
          <span>{{ group.choice.title }} — {{ group.choice.artists.join(', ') }}</span>
          <span v-if="group.choice.versionHint">{{ group.choice.versionHint }}</span>
          <span v-if="group.matchesAlbum" :class="$style.ready">{{ t(albumMatches === 1 ? 'importJobRecommendedAlbum' : 'importJobSameAlbum') }}</span>
          <span v-if="group.count > 1">{{ t('importJobGroupedChoices', { count: group.count }) }}</span>
          <span>{{ group.choice.kind === 'audio' ? group.choice.source?.provider : t('importJobSourceCatalog') }}</span>
        </div>
        <UiButton :variant="group.matchesAlbum && albumMatches === 1 ? 'primary' : 'soft'" :disabled="disabled || !!row?.pending" @click="$emit('choose', group.choice)">
          {{ t('importSelectFoundTrack') }}
        </UiButton>
      </div>
    </details>
  </article>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.row {
  display: grid;
  gap: var(--space-xs);
  padding-block: var(--space-sm);
  border-block-end: var(--border-width) solid var(--color-panel-border);
}

.top, .choice {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.copy {
  display: grid;
  min-inline-size: 0;
  gap: var(--space-xs);
  overflow-wrap: anywhere;
}

.copy span, .row p, .status {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.row p {
  margin: 0;
}

.ready {
  color: var(--color-accent);
}

.options {
  padding: var(--space-xs) var(--space-sm);
  border-radius: var(--radius-control);
  background: var(--color-field);
}

.options summary {
  cursor: pointer;
}

.choice {
  padding-block: var(--space-sm);
  border-block-start: var(--border-width) solid var(--color-panel-border);
}
</style>
