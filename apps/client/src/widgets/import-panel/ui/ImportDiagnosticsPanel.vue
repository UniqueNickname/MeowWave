<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DiagnosticRowState, ImportDiagnosticStage } from '../model/importDiagnostics'
import type { ImportJob } from '../model/importJobTypes'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure } from '../../../shared/ui'
import { unresolvedDiagnosticRows } from '../model/importDiagnostics'

const props = defineProps<{ job: ImportJob; directory?: string; logFailed: boolean }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const rows = computed(() => unresolvedDiagnosticRows(props.job))
const limit = ref(30)
watch(() => props.job.id, () => { limit.value = 30 })
const stages: Record<ImportDiagnosticStage, keyof Messages> = {
  job: 'importDiagStageJob', preview: 'importDiagStagePreview', artist: 'importDiagStageArtist',
  track: 'importDiagStageTrack', lookup: 'importDiagStageLookup', publish: 'importDiagStagePublish',
  create_playlist: 'importDiagStageCreate', append_playlist: 'importDiagStageAppend',
  confirm: 'importDiagStageConfirm', checkpoint: 'importDiagStageCheckpoint',
}
const states: Partial<Record<DiagnosticRowState, keyof Messages>> = {
  missing: 'importDiagMissing', unavailable: 'importDiagUnavailable',
  pending_append: 'importDiagPendingAppend', skipped: 'importDiagSkipped',
}
const explanations: Record<string, keyof Messages> = {
  PROVIDER_NO_MATCH: 'importDiagNoResults', PROVIDER_METADATA_MISMATCH: 'importDiagMetadataMismatch',
  PROVIDER_PARTIAL: 'importDiagProviderPartial', PROVIDER_DISABLED: 'importDiagProviderDisabled',
  PROVIDER_COOLDOWN: 'importDiagProviderCooldown', PROVIDER_MATCHES: 'importDiagProviderMatches',
  NO_ENABLED_PROVIDERS: 'importDiagNoProviders', CANDIDATES_REJECTED: 'importDiagRejected',
  MISSING_METADATA: 'importDiagMissingMetadata', INDEX_NO_MATCH: 'importDiagIndexNoMatch',
  INDEX_PARTIAL: 'importDiagProviderPartial', ARTIST_ANALYSIS_STALLED: 'importDiagArtistStalled', ARTIST_NO_PAGE: 'importDiagArtistNoPage', INDEX_PARTIAL_CREDITS: 'importDiagPartialCredits', PARTIAL_CREDITS_MATCH: 'importDiagPartialCredits',
  TRACK_NOT_FOUND: 'importDiagTrackNotFound', CATALOG_NO_RECORDING: 'importDiagTrackNotFound',
  SERVICE_UNAVAILABLE: 'importDiagServerUnavailable', SERVER_UNREACHABLE: 'importDiagServerUnavailable',
}
const failureTrack = computed(() => props.job.items.find(item => item.line_id === props.job.lastFailure?.line))
const failureReason = computed(() => {
  const code = props.job.lastFailure?.code
  if (code === 'IDEMPOTENCY_MISMATCH' || code === 'SYNC_CONFLICT') return t('importDiagConflict')
  if (code === 'IMPORT_PREVIEW_EXPIRED' || code === 'IMPORT_PREVIEW_NOT_FOUND') return t('importDiagPreviewExpired')
  if (code === 'SERVER_UNREACHABLE' || code === 'SERVICE_UNAVAILABLE') return t('importDiagServerUnavailable')
  if (code === 'TRACK_NOT_FOUND') return t('importDiagTrackNotFound')
  if (code === 'VALIDATION_FAILED') return t('importDiagInvalid')
  return t('importDiagFailed')
})
const logPath = computed(() => props.directory ? `${props.directory}\\${props.job.id}.json` : '')
</script>

<template>
  <section v-if="job.error || rows.length || logPath || logFailed" :class="$style.diagnostics" :aria-label="t('importDiagHeading')">
    <div v-if="job.error" role="alert" :class="$style.failure">
      <strong>{{ job.lastFailure ? failureReason : t('importDiagLegacyError') }}</strong>
      <span v-if="job.lastFailure">{{ t('importDiagFailureStage', { stage: t(stages[job.lastFailure.stage]), code: job.lastFailure.code }) }}</span>
      <span v-if="failureTrack">{{ failureTrack.artists?.join(', ') }} · {{ failureTrack.title }}</span>
    </div>
    <UiDisclosure v-if="rows.length" :label="t('importDiagUnresolved', { count: rows.length })">
      <p>{{ t('importDiagUnresolvedHint') }}</p>
      <ol :class="$style.rows">
        <li v-for="row in rows.slice(0, limit)" :key="row.line" :class="$style.row">
          <div :class="$style.track">
            <span>{{ row.position }}.</span>
            <div>
              <strong>{{ row.title || t('importDiagUnknownTrack') }}</strong>
              <span v-if="row.artists.length || row.album">{{ [row.artists.join(', '), row.album].filter(Boolean).join(' · ') }}</span>
            </div>
            <span :class="$style.state">{{ t(states[row.state] ?? 'importDiagUnavailable') }}</span>
          </div>
          <UiDisclosure v-if="row.events.length" :label="t('importDiagDetails')" compact>
            <ul :class="$style.events">
              <li v-for="(event, index) in row.events" :key="index">
                {{ t(stages[event.stage]) }}<template v-if="event.provider">
                  · {{ event.provider }}
                </template><template v-if="explanations[event.code]">
                  · {{ t(explanations[event.code]!) }}
                </template> · <code>{{ event.code }}</code><template v-if="event.count !== undefined">
                  ({{ event.count }})
                </template>
              </li>
            </ul>
          </UiDisclosure>
          <span v-else :class="$style.note">{{ t('importDiagNoHistory') }}</span>
        </li>
      </ol>
      <UiButton v-if="rows.length > limit" variant="ghost" @click="limit += 30">
        {{ t('importJobShowMore') }}
      </UiButton>
    </UiDisclosure>
    <p v-if="logFailed" role="alert">
      {{ t('importDiagLogFailed') }}
    </p>
    <UiDisclosure v-if="logPath" :label="t('importDiagLog')" compact>
      <p>{{ t('importDiagLogHint') }}</p>
      <code :class="$style.path">{{ logPath }}</code>
    </UiDisclosure>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.diagnostics, .failure, .track > div {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.diagnostics p, .rows, .events {
  margin: 0;
}

.failure, .rows, .events {
  padding: var(--space-sm);
}

.failure {
  border-radius: var(--radius-control);
  background: var(--color-field);
}

.rows, .events {
  display: grid;
  gap: var(--space-sm);
  list-style: none;
}

.row {
  display: grid;
  gap: var(--space-xs);
  padding-block-end: var(--space-sm);
  border-block-end: var(--border-width) solid var(--color-panel-border);
}

.track {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: start;
  gap: var(--space-sm);
  overflow-wrap: anywhere;
}

.track span, .note, .events, .path, .failure span, .diagnostics p {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.state {
  max-inline-size: 12rem;

  @include type.text-align-end;
}

.path, .events {
  overflow-wrap: anywhere;
  user-select: text;
}

@media (width <= 480px) {
  .track {
    grid-template-columns: auto minmax(0, 1fr);
  }

  .state {
    grid-column: 2;

    @include type.text-align-start;
  }
}
</style>
