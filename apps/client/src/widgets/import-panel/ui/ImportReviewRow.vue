<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ReviewCandidate, ReviewRow } from '../model/importReview'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'
import ImportCandidateCard from './ImportCandidateCard.vue'

const props = defineProps<{ entry: ReviewRow; active: boolean; disabled: boolean }>()
defineEmits<{ choose: [candidate: ReviewCandidate]; skip: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const albumMatches = computed(() => props.entry.candidates.filter(candidate => candidate.matchesAlbum).length)
const status = computed<keyof Messages>(() => {
  const { entry, active } = props
  if (entry.duplicate) return 'importJobDuplicate'
  if (entry.state === 'skipped') return 'importJobSkipped'
  if (entry.state === 'resolved') return entry.automatic ? 'importJobAutomaticReady' : 'importJobReady'
  if (entry.state === 'found') return 'importJobNeedsChoice'
  if (entry.state === 'missing') return 'importJobNotFound'
  if (entry.lookup?.pending) return active ? 'importJobResolving' : 'importJobChoiceQueued'
  return active ? 'importWorking' : 'importJobWaiting'
})
function duration(ms?: number) {
  if (!ms) return '—'
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <article :class="$style.row" :data-import-line="entry.item.line_id">
    <div :class="$style.top">
      <div :class="$style.copy">
        <strong>{{ entry.item.payload.title }}</strong>
        <span>{{ entry.item.payload.artists?.join(', ') || '—' }} · {{ duration(entry.item.payload.duration_ms) }}</span>
        <span v-if="entry.album">{{ t('importColumnAlbum') }}: {{ entry.album }}</span>
      </div>
      <span :class="[$style.status, { [$style.ready]: entry.state === 'resolved' }]">{{ t(status) }}</span>
    </div>
    <p v-if="entry.lookup?.partial && entry.state !== 'resolved'">
      {{ t('importLookupPartial') }}
    </p>
    <p v-if="entry.lookup?.failed && entry.state !== 'skipped'" role="alert">
      {{ t('importExternalFailed') }}
    </p>
    <p v-if="entry.automatic && entry.lookup?.pending">
      {{ t('importJobAutomaticPending') }}
    </p>
    <details v-if="entry.candidates.length && entry.state !== 'pending'" :class="$style.options" :open="entry.state === 'found'">
      <summary>{{ t('importJobAlternative', { count: entry.candidates.length }) }}</summary>
      <ImportCandidateCard
        v-for="candidate in entry.candidates" :key="candidate.key" :candidate="candidate"
        :disabled="disabled" :recommended="albumMatches === 1" @choose="$emit('choose', candidate)"
      />
      <UiButton v-if="entry.state !== 'skipped'" variant="ghost" :disabled="disabled" @click="$emit('skip')">
        {{ t('importSkip') }}
      </UiButton>
    </details>
  </article>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.row, .copy {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.row {
  padding-block: var(--space-sm);
  border-block-end: var(--border-width) solid var(--color-panel-border);
}

.top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--space-sm);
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

.options summary {
  cursor: pointer;
}

.options > :not(summary) {
  margin-block-start: var(--space-xs);
}
</style>
