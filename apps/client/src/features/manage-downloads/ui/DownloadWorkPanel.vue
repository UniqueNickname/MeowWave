<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem } from '../../../shared/platform'
import type { EmbeddingAnalysisStatus, LyricsLibraryStatus, WorkTrack } from '../../../shared/platform/downloads'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { markLyricsMissing, readEmbeddingAnalysisStatus, readLyricsLibraryStatus, retryMissingLyrics, setEmbeddingParallelism } from '../../../shared/platform/downloads'
import { lyricsBackfillActivity, lyricsBackfillWait } from '../../../shared/platform/lyrics-activity'
import { UiButton, UiSelect } from '../../../shared/ui'
import DownloadRow from './DownloadRow.vue'

const props = defineProps<{ kind: 'lyrics' | 'embeddings'; profile: string; items: DownloadItem[] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const lyrics = ref<LyricsLibraryStatus>()
const embeddings = ref<EmbeddingAnalysisStatus>()
const unavailable = ref(false)
const retrying = ref(false)
const retryFailed = ref(false)
const marking = ref<string>()
const markFailed = ref(false)
const savingParallelism = ref(false)
const parallelismFailed = ref(false)
const parallelismOptions = Array.from({ length: 20 }, (_, index) => ({ value: String(index + 1), label: String(index + 1) }))
let timer: ReturnType<typeof setInterval> | undefined
let disposed = false
let refreshing = false
const isLyrics = computed(() => props.kind === 'lyrics')
const total = computed(() => isLyrics.value ? lyrics.value?.total : embeddings.value?.total)
const done = computed(() => isLyrics.value ? (lyrics.value?.found ?? 0) + (lyrics.value?.missing ?? 0) : embeddings.value?.complete ?? 0)
const retryCount = computed(() => isLyrics.value ? lyrics.value?.retry ?? 0 : embeddings.value?.retry ?? 0)
const activeId = computed(() => isLyrics.value
  ? (lyricsBackfillActivity.value?.profile === props.profile ? lyricsBackfillActivity.value.recordingId : undefined)
  : embeddings.value?.recording_id ?? undefined)
const rateLimited = computed(() => isLyrics.value && lyricsBackfillWait.value?.profile === props.profile)
const stage = computed(() => isLyrics.value
  ? activeId.value ? 'searching' : (lyrics.value?.pending ?? 0) > 0 ? 'waiting' : 'idle'
  : embeddings.value?.phase ?? 'checking')
const activeStages = ['searching', 'verifying', 'claiming', 'analyzing', 'publishing', 'waiting_capacity', 'rate_limited']
const blockedStages = ['package_missing', 'package_invalid', 'model_missing', 'not_trusted', 'server_unavailable', 'server_capacity_disabled', 'paused', 'unsupported']
const pending = computed(() => Math.max(0, (total.value ?? 0) - done.value))
const trackById = computed(() => new Map(props.items.map(item => [item.recording_id, item])))
const rows = computed(() => {
  const tracks = isLyrics.value ? lyrics.value?.tracks ?? [] : embeddings.value?.tracks ?? []
  if (!isLyrics.value) return tracks
  const current = activeId.value
  const latest = lyrics.value?.last_failure
  const priority: WorkTrack[] = []
  if (current) priority.push({ recording_id: current, phase: stage.value })
  if (latest && latest.recording_id !== current) priority.push(latest)
  const ids = new Set(priority.map(item => item.recording_id))
  return [...priority, ...tracks.filter(item => !ids.has(item.recording_id) && ['queued', 'retry'].includes(item.phase))].slice(0, 40)
})
const loaded = computed(() => isLyrics.value ? !!lyrics.value : !!embeddings.value)
const known = computed(() => isLyrics.value || embeddings.value?.model_known === true)

function formatDuration(ms: number) {
  const seconds = Math.max(0, Math.ceil(ms / 1000))
  const days = Math.floor(seconds / 86400)
  const hours = Math.floor(seconds / 3600) % 24
  const minutes = Math.floor(seconds / 60) % 60
  const rest = seconds % 60
  if (days) return t('downloadWorkDaysHours', { days, hours })
  if (hours) return t('downloadWorkHoursMinutes', { hours, minutes })
  if (minutes) return rest ? t('downloadWorkMinutesSeconds', { minutes, seconds: rest }) : t('downloadWorkMinutes', { minutes })
  return t('downloadWorkSeconds', { seconds })
}

const averageLabel = computed(() => {
  const ms = isLyrics.value ? lyrics.value?.average_lookup_ms : embeddings.value?.average_analysis_ms
  return ms == null ? t('downloadWorkTimingPending') : formatDuration(ms)
})
const estimateLabel = computed(() => {
  const ms = isLyrics.value ? lyrics.value?.estimated_remaining_ms : embeddings.value?.estimated_remaining_ms
  if (ms === 0) return t('downloadWorkFinished')
  return ms == null ? t('downloadWorkEstimateUnavailable') : formatDuration(ms)
})

const timingSamples = computed(() => isLyrics.value ? lyrics.value?.timing_samples ?? 0 : embeddings.value?.timing_samples ?? 0)
const hasEstimate = computed(() => (isLyrics.value ? lyrics.value?.estimated_remaining_ms ?? 0 : embeddings.value?.estimated_remaining_ms ?? 0) > 0)

function label(phase: string) {
  return t(`downloadWork_${phase}`)
}

function failureLabel(row: WorkTrack) {
  return t(`lyricsFailure_${row.last_error}`)
}

function tone(row: WorkTrack): 'active' | 'ready' | 'error' | undefined {
  if (activeStages.includes(row.phase)) return 'active'
  if (['complete', 'found'].includes(row.phase)) return 'ready'
  if (['retry', 'package_invalid'].includes(row.phase)) return 'error'
  return undefined
}

async function changeParallelism(value: number) {
  if (savingParallelism.value || !embeddings.value || value === embeddings.value.parallelism) return
  savingParallelism.value = true
  parallelismFailed.value = false
  try {
    await setEmbeddingParallelism(value)
    if (!disposed && embeddings.value) {
      embeddings.value = { ...embeddings.value, parallelism: value, timing_samples: 0, average_analysis_ms: null, estimated_remaining_ms: null }
    }
  } catch {
    if (!disposed) parallelismFailed.value = true
  } finally {
    savingParallelism.value = false
    if (!disposed) void refresh()
  }
}

async function refresh() {
  if (refreshing || disposed) return
  refreshing = true
  try {
    if (isLyrics.value) {
      const result = await readLyricsLibraryStatus()
      if (!disposed) lyrics.value = result
    } else {
      const result = await readEmbeddingAnalysisStatus()
      if (!disposed && !savingParallelism.value) embeddings.value = result
    }
    if (!disposed) unavailable.value = false
  } catch {
    if (!disposed) unavailable.value = true
  } finally {
    refreshing = false
  }
}

async function markMissing(recordingId: string) {
  if (marking.value || retrying.value) return
  marking.value = recordingId
  markFailed.value = false
  try {
    await markLyricsMissing(recordingId)
    await refresh()
  } catch {
    if (!disposed) markFailed.value = true
  } finally {
    marking.value = undefined
  }
}

async function retry() {
  if (retrying.value || marking.value) return
  retrying.value = true
  retryFailed.value = false
  try {
    await retryMissingLyrics()
    await refresh()
  } catch {
    if (!disposed) retryFailed.value = true
  } finally {
    retrying.value = false
  }
}

onMounted(() => {
  void refresh()
  timer = setInterval(refresh, 1500)
})
onUnmounted(() => {
  disposed = true
  clearInterval(timer)
})
</script>

<template>
  <section :class="$style.work" :aria-label="t(isLyrics ? 'downloadsTab_lyrics' : 'downloadsTab_embeddings')">
    <div v-if="unavailable" role="alert" :class="$style.notice">
      <span>{{ t('downloadWorkUnavailable') }}</span>
      <UiButton variant="ghost" @click="refresh">
        {{ t('downloadsRefresh') }}
      </UiButton>
    </div>
    <template v-if="loaded && !unavailable">
      <div :class="$style.summary">
        <div :class="$style['summary-header']">
          <h2>{{ t(isLyrics ? 'downloadsTab_lyrics' : 'downloadsTab_embeddings') }}</h2>
          <div v-if="!isLyrics && embeddings?.phase !== 'unsupported'" :class="$style.parallelism">
            <span>{{ t('downloadWorkParallelism') }}</span>
            <div :class="$style['parallelism-controls']">
              <UiSelect
                id="embedding-parallelism" :label="t('downloadWorkParallelism')" :options="parallelismOptions"
                :model-value="String(embeddings?.parallelism ?? 1)" :disabled="savingParallelism"
                @update:model-value="changeParallelism(Number($event))"
              />
            </div>
          </div>
        </div>
        <p v-if="!isLyrics && blockedStages.includes(stage)" role="status" :class="$style.stage">
          {{ label(stage) }}
        </p>
        <small v-if="parallelismFailed" role="alert">{{ t('downloadWorkParallelismFailed') }}</small>
        <small v-if="!isLyrics && embeddings?.server_limit != null && embeddings.server_limit < embeddings.parallelism" :class="$style['capacity-note']">
          {{ t('downloadWorkServerLimit', { count: embeddings.server_limit }) }}
        </small>
        <template v-if="known">
          <div :class="$style.metrics">
            <div v-if="isLyrics">
              <span>{{ t('lyricsLibraryFound') }}</span><strong>{{ lyrics?.found }}</strong>
            </div>
            <div v-if="isLyrics">
              <span>{{ t('lyricsLibraryMissing') }}</span><strong>{{ lyrics?.missing }}</strong>
            </div>
            <div v-else>
              <span>{{ t('downloadWorkDone') }}</span><strong>{{ done }}</strong>
            </div>
            <div v-if="!isLyrics">
              <span>{{ t('downloadWorkAnalyzers') }}</span>
              <strong>{{ embeddings?.analyzing_count ?? 0 }} / {{ embeddings?.parallelism ?? 1 }}</strong>
              <small>{{ t('downloadWorkOtherActive', { count: Math.max(0, (embeddings?.active_count ?? 0) - (embeddings?.analyzing_count ?? 0)) }) }}</small>
            </div>
            <div><span>{{ t('downloadWorkRemaining') }}</span><strong>{{ pending }}</strong></div>
            <div><span>{{ t('downloadWork_retry') }}</span><strong>{{ retryCount }}</strong></div>
          </div>
          <progress v-if="total" :value="done" :max="total" :aria-label="t('downloadWorkProgress', { done, total })" />
          <p>{{ t('downloadWorkProgress', { done, total: total ?? 0 }) }}</p>
          <div :class="$style.timing">
            <div>
              <span>{{ t(isLyrics ? 'downloadWorkLyricsAverage' : 'downloadWorkAverage') }}</span>
              <strong>{{ averageLabel }}</strong>
              <small v-if="timingSamples">{{ t('downloadWorkTimingSamples', { count: timingSamples }) }}</small>
            </div>
            <div>
              <span>{{ t('downloadWorkEstimate') }}</span>
              <strong>{{ estimateLabel }}</strong>
              <small v-if="hasEstimate">{{ t(isLyrics ? 'downloadWorkLyricsEstimateHint' : 'downloadWorkEstimateHint') }}</small>
              <small v-if="rateLimited" role="status">{{ t('downloadWork_rate_limited') }}</small>
            </div>
          </div>
        </template>
        <p v-else-if="embeddings?.phase !== 'unsupported'">
          {{ t('downloadWorkLocalTotal', { total: total ?? 0 }) }}
        </p>
        <UiButton v-if="isLyrics && total" :disabled="retrying || Boolean(marking)" @click="retry">
          {{ t('lyricsLibraryRetry') }}
        </UiButton>
        <p v-if="retryFailed" role="alert">
          {{ t('lyricsLibraryRetryFailed') }}
        </p>
        <p v-if="markFailed" role="alert">
          {{ t('lyricsLibraryMarkMissingFailed') }}
        </p>
      </div>
      <div v-if="rows.length && (known || activeId)" :class="$style.group">
        <h3>{{ t('downloadWorkTracks') }}</h3>
        <ul :class="$style.items">
          <li v-for="row in rows" :key="row.recording_id">
            <DownloadRow
              :title="trackById.get(row.recording_id)?.title ?? t('downloadsCurrent')"
              :artist="trackById.get(row.recording_id)?.artist"
              :album="trackById.get(row.recording_id)?.album"
              :artwork-key="trackById.get(row.recording_id)?.artwork_key"
              :duration-ms="trackById.get(row.recording_id)?.duration_ms"
              :recording-id="row.recording_id" :status="label(row.phase)" :tone="tone(row)"
            >
              <progress v-if="activeStages.includes(row.phase)" :aria-label="label(row.phase)" />
              <span v-if="isLyrics && row.phase === 'retry' && row.last_error">{{ failureLabel(row) }} · {{ t('lyricsFailureAttempts', { count: row.failures ?? 0 }) }}</span>
              <template #actions>
                <UiButton v-if="isLyrics && row.phase === 'retry'" :id="`lyrics-mark-missing-${row.recording_id}`" variant="ghost" :disabled="Boolean(marking) || retrying" @click="markMissing(row.recording_id)">
                  {{ t('lyricsLibraryMarkMissing') }}
                </UiButton>
              </template>
            </DownloadRow>
          </li>
        </ul>
      </div>
    </template>
    <p v-else-if="!unavailable">
      {{ t('downloadsLoading') }}
    </p>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.work, .summary, .group {
  display: grid;
  gap: var(--space-md);
  min-inline-size: 0;
}

.summary, .group {
  padding: var(--space-md);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-panel);
}

.summary h2, .group h3, .summary p {
  margin: 0;
}

.stage {
  color: var(--color-accent);

  @include type.text-weight(semibold);
}

.metrics {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(8rem, 1fr));
  gap: var(--space-sm);
}

.metrics div {
  display: grid;
  gap: var(--space-xs);
  padding: var(--space-sm);
  border-radius: var(--radius-control);
  background: var(--color-field);
}

.metrics small, .capacity-note {
  color: var(--color-text-secondary);

  @include type.text-style(compact);
}

.metrics span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.metrics strong {
  @include type.text-style(title);
  @include type.text-tabular;
}

.summary-header, .parallelism {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}

.summary-header {
  justify-content: space-between;
}

.parallelism {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.parallelism-controls {
  inline-size: 6rem;
  flex: none;
}

.timing {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 12rem), 1fr));
  gap: var(--space-sm) var(--space-lg);
  border-block-start: var(--border-width) solid var(--color-panel-border);
  padding-block-start: var(--space-sm);
}

.timing > div {
  display: grid;
  gap: var(--space-xs);
  align-content: start;
}

.timing span, .timing small {
  color: var(--color-text-secondary);

  @include type.text-style(compact);
}

.timing strong {
  color: var(--color-text-primary);

  @include type.text-style(body);
  @include type.text-tabular;
}

.items {
  padding: 0;
  margin: 0;
  list-style: none;
}

.items li + li {
  border-block-start: var(--border-width) solid var(--color-panel-border);
}

.work progress {
  inline-size: 100%;
  block-size: 0.35rem;
  accent-color: var(--color-accent);
}

.items progress {
  inline-size: 5rem;
}

.notice {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}
</style>
