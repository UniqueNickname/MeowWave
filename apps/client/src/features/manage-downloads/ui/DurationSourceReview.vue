<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { invoke } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

interface Candidate {
  video_id: string
  title: string
  channel: string | null
  expected_ms: number
  actual_ms: number
}
const props = defineProps<{ item: QueuedDownload; disabled?: boolean }>()
const emit = defineEmits<{ queued: [operation: string]; busy: [value: boolean]; select: [videoId: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const candidates = ref<Candidate[]>([])
const busy = ref(false)
const loading = ref(true)
const failed = ref(false)
const identity = () => ({ recordingId: props.item.recording_id, discoveryId: props.item.discovery_id ?? null })
function identityReview(candidate: Candidate) {
  return Math.abs(candidate.actual_ms - candidate.expected_ms) <= 5000
}
function duration(ms: number) {
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
onMounted(async () => {
  try {
    candidates.value = await invoke<Candidate[]>('download_review_candidates', identity()) ?? []
  } catch {
    failed.value = true
  } finally {
    loading.value = false
  }
})
async function open(candidate: Candidate) {
  try {
    await invoke('download_review_open', { ...identity(), videoId: candidate.video_id })
  } catch {
    failed.value = true
  }
}
async function decide(candidate: Candidate, mode: 'silence' | 'cut' | 'keep' | 'reject') {
  if (busy.value) return
  busy.value = true
  emit('busy', true)
  failed.value = false
  try {
    const item = props.item
    const operation = await invoke<string | null>('download_review_decide', {
      request: {
        recording_id: item.recording_id, discovery_id: item.discovery_id ?? null, title: item.title,
        artist: item.artist ?? null, album: item.album ?? null, duration_ms: item.duration_ms ?? null,
      },
      videoId: candidate.video_id, mode,
    })
    if (mode === 'reject') candidates.value = candidates.value.filter(row => row.video_id !== candidate.video_id)
    else if (operation) emit('queued', operation)
    else failed.value = true
  } catch {
    failed.value = true
  } finally {
    busy.value = false
    emit('busy', false)
  }
}
</script>

<template>
  <section :class="$style.review">
    <strong>{{ t('downloadReviewTitle') }}</strong>
    <span v-if="loading">{{ t('downloadsLoading') }}</span>
    <span v-else-if="!candidates.length && !failed">{{ t('downloadReviewEmpty') }}</span>
    <div v-for="candidate in candidates" :key="candidate.video_id" :class="$style.candidate">
      <strong>{{ candidate.title }}</strong>
      <span>{{ candidate.channel }} · YouTube</span>
      <span>{{ t('downloadReviewDurations', { expected: duration(candidate.expected_ms), actual: duration(candidate.actual_ms) }) }}</span>
      <UiButton :disabled="disabled || busy" @click="open(candidate)">
        {{ t('downloadReviewOpen') }}
      </UiButton>
      <span v-if="identityReview(candidate)">{{ t('downloadReviewIdentityHint') }}</span>
      <UiButton v-if="identityReview(candidate)" :disabled="disabled || busy" @click="emit('select', candidate.video_id)">
        {{ t('downloadReviewSelect') }}
      </UiButton>
      <UiButton v-if="!identityReview(candidate) && candidate.actual_ms > candidate.expected_ms" :disabled="disabled || busy" @click="decide(candidate, 'silence')">
        {{ t('downloadReviewSilence') }}
      </UiButton>
      <UiButton v-if="!identityReview(candidate) && candidate.actual_ms > candidate.expected_ms" :disabled="disabled || busy" :title="t('downloadReviewCutWarning')" @click="decide(candidate, 'cut')">
        {{ t('downloadReviewCut') }}
      </UiButton>
      <UiButton v-if="!identityReview(candidate)" :disabled="disabled || busy" @click="decide(candidate, 'keep')">
        {{ t('downloadReviewKeep') }}
      </UiButton>
      <UiButton variant="ghost" :disabled="disabled || busy" @click="decide(candidate, 'reject')">
        {{ t('downloadReviewReject') }}
      </UiButton>
    </div>
    <span v-if="failed" role="alert">{{ t('downloadReviewFailed') }}</span>
  </section>
</template>

<style module lang="scss">
.review, .candidate {
  display: grid;
  gap: var(--space-sm);
}

.candidate {
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
  overflow-wrap: anywhere;
}
</style>
