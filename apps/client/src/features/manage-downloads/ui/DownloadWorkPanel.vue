<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem } from '../../../shared/platform'
import type { EmbeddingAnalysisStatus, LyricsLibraryStatus, WorkTrack } from '../../../shared/platform/downloads'
import { AudioLines, Minus, Plus, RotateCw } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { markLyricsMissing, readEmbeddingAnalysisStatus, readLyricsLibraryStatus, retryMissingLyrics, setEmbeddingParallelism } from '../../../shared/platform/downloads'
import { lyricsBackfillActivity, lyricsBackfillWait } from '../../../shared/platform/lyrics-activity'
import { UiButton, UiIconButton, UiSelect } from '../../../shared/ui'
import DownloadDashboardLayout from './DownloadDashboardLayout.vue'
import summary from './DownloadDashboardSummary.module.scss'
import DownloadRow from './DownloadRow.vue'

const props = defineProps<{ kind: 'lyrics' | 'embeddings'; profile: string; items: DownloadItem[] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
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
  return [...priority, ...tracks.filter(item => !ids.has(item.recording_id) && (['queued', 'retry'].includes(item.phase) || pending.value > 0 && ['found', 'missing'].includes(item.phase)))].slice(0, 40)
})
const loaded = computed(() => isLyrics.value ? !!lyrics.value : !!embeddings.value)
const known = computed(() => isLyrics.value || embeddings.value?.model_known === true)
function rowSource(row: WorkTrack) {
  if (isLyrics.value) {
    if (row.recording_id === activeId.value) return t('downloadDashboardNow')
    return row.phase === 'queued' ? t('downloadDashboardNext') : undefined
  }
  const track = trackById.value.get(row.recording_id)
  if (!track) return undefined
  const container = track.file_details?.audio?.container?.toUpperCase()
  const size = t('downloadBytes', { size: (track.size_bytes / 1048576).toFixed(1) })
  return container ? `${container} · ${size}` : size
}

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

defineExpose({ refresh })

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
  <DownloadDashboardLayout
    :title="t(isLyrics ? 'downloadDashboardWorkLyrics' : 'downloadDashboardWorkEmbeddings')"
    :caption="t(isLyrics ? 'downloadDashboardTasks' : 'downloadDashboardNearby', { count: isLyrics ? pending : rows.length })"
    :column-names="[t('downloadDashboardTrack'), t(isLyrics ? 'downloadDashboardCheck' : 'downloadDashboardFile'), t(isLyrics ? 'downloadDashboardState' : 'downloadDashboardAnalysisStage')]"
    :summary-title="t(isLyrics ? 'downloadDashboardLyricsSummary' : 'downloadDashboardEmbeddingsSummary')"
  >
    <div v-if="unavailable" role="alert" :class="$style.notice">
      {{ t('downloadWorkUnavailable') }}
    </div>
    <template v-else-if="loaded">
      <ul v-if="rows.length && (known || activeId)" :class="$style.items">
        <li v-for="row in rows" :key="row.recording_id">
          <DownloadRow
            :title="trackById.get(row.recording_id)?.title ?? t('downloadsCurrent')"
            :artist="trackById.get(row.recording_id)?.artist"
            :album="trackById.get(row.recording_id)?.album"
            :artwork-key="trackById.get(row.recording_id)?.artwork_key"
            :duration-ms="trackById.get(row.recording_id)?.duration_ms"
            :recording-id="row.recording_id" :status="label(row.phase)" :tone="tone(row)" :source="rowSource(row)"
          >
            <progress v-if="isLyrics && activeStages.includes(row.phase)" :class="summary.progress" :aria-label="label(row.phase)" />
            <span v-if="isLyrics && row.phase === 'retry' && row.last_error">{{ failureLabel(row) }} · {{ t('lyricsFailureAttempts', { count: row.failures ?? 0 }) }}</span>
            <template #actions>
              <AudioLines v-if="!isLyrics && activeStages.includes(row.phase)" :class="$style.wave" :size="30" aria-hidden="true" />
              <UiButton v-if="isLyrics && row.phase === 'retry'" :id="`lyrics-mark-missing-${row.recording_id}`" variant="ghost" :disabled="Boolean(marking) || retrying" @click="markMissing(row.recording_id)">
                {{ t('lyricsLibraryMarkMissing') }}
              </UiButton>
            </template>
          </DownloadRow>
        </li>
      </ul>
      <p v-else-if="!blockedStages.includes(stage)" :class="$style.empty">
        {{ t('downloadWork_idle') }}
      </p>
    </template>
    <p v-else :class="$style.empty">
      {{ t('downloadsLoading') }}
    </p>

    <template #summary>
      <template v-if="loaded && !unavailable">
        <template v-if="known">
          <div :class="summary.section">
            <span :class="summary.label">{{ t(isLyrics ? 'downloadDashboardChecked' : 'downloadWorkDone') }}</span>
            <div :class="summary.headline">
              <strong>{{ done.toLocaleString(locale) }}</strong>
              <span>{{ t('downloadDashboardOf', { count: (total ?? 0).toLocaleString(locale) }) }}</span>
            </div>
            <p :class="$style['visually-hidden']">
              {{ t('downloadWorkProgress', { done, total: total ?? 0 }) }}
            </p>
            <progress v-if="total" :value="done" :max="total" :class="summary.progress" :aria-label="t('downloadWorkProgress', { done, total })" />
          </div>
          <div :class="[summary.section, summary.metrics]">
            <div v-if="isLyrics">
              <span>{{ t('lyricsLibraryFound') }}</span><strong>{{ lyrics?.found }}</strong>
            </div>
            <div v-if="isLyrics">
              <span>{{ t('lyricsLibraryMissing') }}</span><strong>{{ lyrics?.missing }}</strong>
            </div>
            <div v-if="!isLyrics">
              <span>{{ t('downloadWorkAnalyzers') }}</span>
              <strong>{{ embeddings?.analyzing_count ?? 0 }} / {{ embeddings?.parallelism ?? 1 }}</strong>
              <small>{{ t('downloadWorkOtherActive', { count: Math.max(0, (embeddings?.active_count ?? 0) - (embeddings?.analyzing_count ?? 0)) }) }}</small>
            </div>
            <div v-if="!isLyrics">
              <span>{{ t('downloadWorkRemaining') }}</span>
              <strong>{{ pending }}</strong>
              <small>{{ t('downloadWorkEstimate') }}: {{ estimateLabel }}</small>
            </div>
            <div v-if="!isLyrics && retryCount">
              <span>{{ t('downloadWork_retry') }}</span><strong :class="summary.error">{{ retryCount }}</strong>
            </div>
          </div>
        </template>
        <div v-if="!isLyrics" :class="summary.section">
          <h3>{{ t('downloadDashboardModel') }}</h3>
          <p v-if="blockedStages.includes(stage)" role="status" :class="summary.accent">
            {{ label(stage) }}
          </p>
          <p v-else-if="known" :class="summary.accent">
            {{ t('downloadDashboardModelKnown') }}
          </p>
          <p v-if="!known && embeddings?.phase !== 'unsupported'" :class="summary.detail">
            {{ t('downloadWorkLocalTotal', { total: total ?? 0 }) }}
          </p>
          <div v-if="known" :class="summary['info-row']">
            <span :class="summary.detail">{{ t('downloadWorkAverage') }}</span>
            <strong>{{ averageLabel }}</strong>
          </div>
          <small v-if="known && timingSamples" :title="hasEstimate ? t('downloadWorkEstimateHint') : undefined">{{ t('downloadWorkTimingSamples', { count: timingSamples }) }}</small>
        </div>
        <div v-if="isLyrics && known" :class="summary.section">
          <h3>{{ t(isLyrics ? 'downloadDashboardWorkLyrics' : 'downloadDashboardWorkEmbeddings') }}</h3>
          <div :class="$style.timing">
            <div>
              <span>{{ t('downloadWorkEstimate') }}</span>
              <strong>{{ estimateLabel }}</strong>
              <small v-if="rateLimited" role="status">{{ t('downloadWork_rate_limited') }}</small>
            </div>
            <div>
              <span>{{ t(isLyrics ? 'downloadWorkLyricsAverage' : 'downloadWorkAverage') }}</span>
              <strong>{{ averageLabel }}</strong>
              <small v-if="timingSamples">{{ t('downloadWorkTimingSamples', { count: timingSamples }) }}</small>
            </div>
          </div>
          <small v-if="hasEstimate">{{ t('downloadWorkLyricsEstimateHint') }}</small>
          <progress v-if="total" :value="done" :max="total" :class="[summary.progress, summary.iris]" :aria-label="t('downloadWorkProgress', { done, total })" />
          <div :class="summary['info-row']">
            <span :class="summary.detail">{{ t('downloadWorkRemaining') }}: {{ pending }}</span>
            <span v-if="retryCount" :class="summary.error">{{ t('downloadDashboardErrors') }}: {{ retryCount }}</span>
          </div>
          <div v-if="total" :class="summary.actions">
            <UiButton variant="primary" :disabled="retrying || Boolean(marking)" @click="retry">
              <RotateCw :size="19" aria-hidden="true" />
              {{ t('lyricsLibraryRetry') }}
            </UiButton>
          </div>
          <p v-if="retryFailed" role="alert" :class="summary.notice">
            {{ t('lyricsLibraryRetryFailed') }}
          </p>
          <p v-if="markFailed" role="alert" :class="summary.notice">
            {{ t('lyricsLibraryMarkMissingFailed') }}
          </p>
        </div>
      </template>
      <p v-else :class="summary.detail">
        {{ t(unavailable ? 'downloadWorkUnavailable' : 'downloadsLoading') }}
      </p>
    </template>
    <template v-if="loaded && !unavailable && !isLyrics && embeddings?.phase !== 'unsupported'" #summary-footer>
      <div :class="[$style['analysis-footer'], summary.section]">
        <div :class="summary['info-row']">
          <strong>{{ t('downloadWorkParallelism') }}</strong>
          <div :class="$style['parallelism-controls']">
            <UiIconButton compact :label="t('downloadDashboardLessParallelism')" :disabled="savingParallelism || (embeddings?.parallelism ?? 1) <= 1" @click="changeParallelism((embeddings?.parallelism ?? 1) - 1)">
              <Minus :size="17" aria-hidden="true" />
            </UiIconButton>
            <UiSelect
              id="embedding-parallelism" :label="t('downloadWorkParallelism')" :options="parallelismOptions"
              :model-value="String(embeddings?.parallelism ?? 1)" :disabled="savingParallelism"
              @update:model-value="changeParallelism(Number($event))"
            />
            <UiIconButton compact :label="t('downloadDashboardMoreParallelism')" :disabled="savingParallelism || (embeddings?.parallelism ?? 1) >= 20" @click="changeParallelism((embeddings?.parallelism ?? 1) + 1)">
              <Plus :size="17" aria-hidden="true" />
            </UiIconButton>
          </div>
        </div>
        <small v-if="parallelismFailed" role="alert">{{ t('downloadWorkParallelismFailed') }}</small>
        <small v-if="embeddings?.server_limit != null && embeddings.server_limit < embeddings.parallelism" :class="summary.detail">
          {{ t('downloadWorkServerLimit', { count: embeddings.server_limit }) }}
        </small>
      </div>
    </template>
  </DownloadDashboardLayout>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.items {
  padding: 0;
  margin: 0;
  list-style: none;
}

.items li + li {
  border-block-start: var(--border-width) solid var(--glass-border);
}

.wave {
  color: var(--color-iris);
  margin-inline: var(--space-md);
}

.empty {
  color: var(--color-text-secondary);
}

.notice {
  color: var(--color-error);
}

.timing {
  display: grid;
  gap: var(--space-md);
  grid-template-columns: repeat(2, minmax(0, 1fr));
}

.timing > div {
  display: grid;
  min-inline-size: 0;
  gap: var(--space-xs);
}

.timing span, .timing small {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.timing strong {
  @include type.text-style(track-title);
  @include type.text-weight(extra-bold);
  @include type.text-tabular;
}

.analysis-footer {
  border-block-start: var(--border-width) solid var(--glass-border);
  padding-block-end: 0;
}

.parallelism-controls {
  display: grid;
  grid-template-columns: auto minmax(3.75rem, 1fr) auto;
  align-items: center;
  min-inline-size: 8.5rem;
  gap: var(--space-xs);
  padding: var(--space-xs);
  border: var(--border-width) solid var(--glass-border);
  border-radius: var(--radius-pill);
  background: var(--ag-control-fill, var(--color-field));
}

.visually-hidden {
  position: absolute;
  inline-size: 1px;
  block-size: 1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
}
</style>
