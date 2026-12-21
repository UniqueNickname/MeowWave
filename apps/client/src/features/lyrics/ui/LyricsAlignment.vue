<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AlignmentState, LyricsAlignment } from '../model/alignment'
import { computed, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiModal } from '../../../shared/ui'

const props = defineProps<{ alignment: LyricsAlignment }>()
const emit = defineEmits<{ close: [] }>()
const headingId = useId()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { status, pending, failed, canStart, act, refresh } = props.alignment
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
  return error && error !== 'CANCELLED' && error !== 'AUDIO_UNAVAILABLE'
    ? (errorLabels[error] ?? 'lyricsAlignmentFailed')
    : undefined
})
const state = computed(() => status.value?.state)
const active = computed(() => state.value === 'queued' || state.value === 'running')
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
  <UiModal :aria-labelledby="headingId" @close="emit('close')">
    <div :class="$style.body">
      <h2 :id="headingId">
        {{ t('lyricsAlignmentTitle') }}
      </h2>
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
        <UiButton v-else-if="canStart" variant="primary" :disabled="pending" @click="act('enqueue')">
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
        <UiButton variant="ghost" @click="emit('close')">
          {{ t('close') }}
        </UiButton>
      </div>
    </div>
  </UiModal>
</template>

<style module lang="scss">
.body {
  display: grid;
  gap: var(--space-sm);
}

.body h2, .body p {
  margin: 0;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}
</style>
