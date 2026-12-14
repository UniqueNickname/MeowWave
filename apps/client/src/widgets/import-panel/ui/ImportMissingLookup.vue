<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ImportPreviewResult } from '../../../shared/platform'
import type { ImportLookupRow } from '../model/importJobTypes'
import type { MissingChoice } from '../model/missingLookup'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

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
const status = computed<keyof Messages>(() => {
  if (props.row?.recordingId) return 'importJobReady'
  if (props.row?.pending) return 'importJobResolving'
  if (props.active) return 'importWorking'
  if (!props.row) return 'importJobWaiting'
  return props.row.choices.length ? 'importJobFound' : 'importJobNotFound'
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
    <details v-if="row?.choices.length && !row.recordingId" :class="$style.options" :open="row.choices.length === 1">
      <summary>{{ t('importJobAlternative', { count: row.choices.length }) }}</summary>
      <div v-for="choice in row.choices" :key="`${choice.kind}:${choice.id}`" :class="$style.choice">
        <div :class="$style.copy">
          <strong>{{ choice.title }} · {{ duration(choice.length) }}</strong>
          <span>{{ choice.artists.join(', ') }}</span>
          <span v-if="choice.album">{{ choice.album }}</span>
          <span>{{ t(choice.kind === 'audio' ? 'importJobSourceAudio' : 'importJobSourceCatalog') }}</span>
        </div>
        <UiButton :disabled="disabled || !!row.pending" @click="$emit('choose', choice)">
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
