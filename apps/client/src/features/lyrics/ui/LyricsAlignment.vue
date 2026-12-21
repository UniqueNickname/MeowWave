<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AlignmentState, LyricsAlignment } from '../model/alignment'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ alignment: LyricsAlignment }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { status, pending, failed, act, refresh } = props.alignment
const stateLabels: Record<AlignmentState, keyof Messages> = {
  queued: 'lyricsAlignmentQueued',
  running: 'lyricsAlignmentRunning',
  paused: 'lyricsAlignmentPaused',
  cancelled: 'lyricsAlignmentCancelled',
  failed: 'lyricsAlignmentFailed',
  completed: 'lyricsAlignmentCompleted',
}
const errorLabels: Partial<Record<string, keyof Messages>> = {
  MODEL_UNAVAILABLE: 'lyricsAlignmentModelUnavailable',
  AUDIO_UNAVAILABLE: 'lyricsAlignmentAudioUnavailable',
  SOURCE_UNAVAILABLE: 'lyricsAlignmentSourceUnavailable',
  INVALID_INPUT: 'lyricsAlignmentUnsupported',
  AUDIO_CHANGED: 'lyricsAlignmentAudioChanged',
  SOURCE_CHANGED: 'lyricsAlignmentSourceChanged',
  DECODER_UNAVAILABLE: 'lyricsAlignmentDecoderUnavailable',
  UNSUPPORTED_AUDIO: 'lyricsAlignmentUnsupportedAudio',
  UNSUPPORTED_TEXT: 'lyricsAlignmentUnsupportedText',
  LOW_CONFIDENCE: 'lyricsAlignmentLowConfidence',
  ALIGNMENT_FAILED: 'lyricsAlignmentFailed',
  TIMEOUT: 'lyricsAlignmentTimeout',
  RESOURCE_LIMIT: 'lyricsAlignmentResourceLimit',
}
const errorLabel = computed(() => {
  const error = status.value?.error
  return error && error !== 'CANCELLED' ? (errorLabels[error] ?? 'lyricsAlignmentFailed') : undefined
})
const state = computed(() => status.value?.state)
const active = computed(() => state.value === 'queued' || state.value === 'running')
const modelHelp = computed(() => !status.value?.configured || status.value.error === 'MODEL_UNAVAILABLE')
const quality = computed(() => {
  const coverage = status.value?.coverage
  const confidence = status.value?.confidence
  if (coverage == null || confidence == null || !Number.isFinite(coverage) || !Number.isFinite(confidence)) return undefined
  const percent = new Intl.NumberFormat(locale.value, { style: 'percent', maximumFractionDigits: 0 })
  return {
    coverage: percent.format(Math.min(1, Math.max(0, coverage))),
    confidence: percent.format(Math.min(1, Math.max(0, confidence))),
  }
})
</script>

<template>
  <details v-if="status?.available || failed" :class="$style.alignment">
    <summary>{{ t('lyricsAlignmentTitle') }}</summary>
    <div :class="$style.body" tabindex="0">
      <p v-if="!modelHelp && state !== 'completed'">
        {{ t('lyricsAlignmentDescription') }}
      </p>
      <template v-if="status?.available && modelHelp">
        <p>{{ t('lyricsAlignmentInstall') }}</p>
        <code :class="$style.variable">MEOWWAVE_LYRICS_ALIGNMENT_PYTHON</code>
      </template>
      <p v-if="failed" role="alert">
        {{ t('lyricsAlignmentRequestFailed') }}
      </p>
      <p v-else-if="errorLabel || state" role="status">
        {{ t(errorLabel ?? stateLabels[state!]) }}
      </p>
      <p v-if="quality">
        {{ t('lyricsAlignmentQuality', quality) }}
      </p>
      <div :class="$style.actions">
        <UiButton v-if="failed" variant="ghost" @click="refresh">
          {{ t('lyricsAlignmentCheckAgain') }}
        </UiButton>
        <UiButton v-else-if="status?.configured && !state && !errorLabel" variant="ghost" :disabled="pending" @click="act('enqueue')">
          {{ t('lyricsAlignmentStart') }}
        </UiButton>
        <UiButton v-if="active" variant="ghost" :disabled="pending" @click="act('pause')">
          {{ t('lyricsAlignmentPause') }}
        </UiButton>
        <UiButton v-if="state === 'paused' && status?.configured" variant="ghost" :disabled="pending" @click="act('resume')">
          {{ t('lyricsAlignmentResume') }}
        </UiButton>
        <UiButton v-if="active || state === 'paused'" variant="ghost" :disabled="pending" @click="act('cancel')">
          {{ t('lyricsAlignmentCancel') }}
        </UiButton>
        <UiButton v-if="status?.configured && (state === 'failed' || state === 'cancelled')" variant="ghost" :disabled="pending" @click="act('retry')">
          {{ t('lyricsAlignmentRetry') }}
        </UiButton>
      </div>
    </div>
  </details>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.alignment {
  min-inline-size: 0;
  overflow-wrap: anywhere;

  @include type.text-style(secondary);
}

.alignment summary {
  display: list-item;
  inline-size: fit-content;
  max-inline-size: 100%;
  padding: var(--space-xs) var(--space-sm);
  color: var(--color-text-primary);
  cursor: pointer;
}

.body {
  display: grid;
  gap: var(--space-xs);
  max-block-size: min(32vh, 14rem);
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: var(--space-xs) var(--space-sm);
}

.body p {
  margin: 0;
}

.variable {
  overflow-wrap: anywhere;
  white-space: normal;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}
</style>
