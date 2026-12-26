<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidArtworkWork, AndroidMediaWork, AndroidMediaWorkKind } from '../../../shared/platform'
import { AudioLines, Check, CircleAlert, Download, Image } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidLyrics, androidMediaWork } from '../../../shared/platform'
import { UiButton, UiIconButton } from '../../../shared/ui'
import AndroidMobileCover from './AndroidMobileCover.vue'

const props = defineProps<{ kind: AndroidMediaWorkKind }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const work = ref<AndroidMediaWork>()
const artwork = ref<AndroidArtworkWork>()
const loading = ref(false)
const failed = ref(false)
const reading = ref<string>()
const localStatus = ref<Record<string, string>>({})
let disposed = false
let timer: ReturnType<typeof setInterval>
const isLyrics = computed(() => props.kind === 'lyrics')
const isArtwork = computed(() => props.kind === 'artwork')
const loaded = computed(() => !!(work.value || artwork.value))
const total = computed(() => artwork.value?.total ?? work.value?.total ?? 0)
const done = computed(() => artwork.value?.ready ?? (work.value?.complete ?? 0) + (isLyrics.value ? work.value?.missing ?? 0 : 0))
const active = computed(() => artwork.value?.active ?? work.value?.active ?? 0)
const waiting = computed(() => isArtwork.value ? Math.max(0, total.value - done.value - active.value) : work.value?.pending ?? 0)
const count = computed(() => artwork.value?.items.length ?? work.value?.items.length ?? 0)
const percent = computed(() => total.value ? Math.min(100, Math.round(done.value * 100 / total.value)) : 0)
const sectionLabel = computed(() => t(isArtwork.value ? 'downloadsTab_artwork' : isLyrics.value ? 'downloadsTab_lyrics' : 'downloadsTab_embeddings'))
const number = (value: number) => value.toLocaleString(locale.value)
function duration(ms: number | null) {
  if (ms == null) return ''
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
function phaseLabel(phase: string) {
  switch (phase) {
    case 'ready': return t(isLyrics.value ? 'lyricsLibraryFound' : 'downloadWorkDone')
    case 'missing': return t('lyricsLibraryMissing')
    case 'retry': return t('androidDownloads.workRetry')
    case 'pending': return t('androidDownloads.workWaiting')
    case 'queued': return t('downloadWork_queued')
    case 'running': return t('downloadWorkActive')
    case 'failed': return t('androidDownloads.states.failed')
    case 'not_queued': return t('androidDownloads.workNotQueued')
    default: return t('downloadDashboardUnknown')
  }
}
function artworkLabel(phase: string) {
  return ['ready', 'processing', 'queued', 'waiting_original', 'storage_unavailable'].includes(phase) ? t(`artworkQueue_${phase}`) : t('downloadDashboardUnknown')
}
function digest(value: string) {
  return `${value.slice(0, 8)}…${value.slice(-8)}`
}
async function refresh() {
  if (disposed || loading.value || document.hidden) return
  loading.value = true
  try {
    if (props.kind === 'artwork') {
      const result = await androidMediaWork.artwork()
      if (!disposed) artwork.value = result
    } else {
      const result = await androidMediaWork.tracks(props.kind)
      if (!disposed) work.value = result
    }
    if (!disposed) failed.value = false
  } catch {
    if (!disposed) failed.value = true
  } finally { if (!disposed) loading.value = false }
}
async function readPublished(id: string) {
  if (reading.value || disposed) return
  reading.value = id
  localStatus.value = {}
  try {
    // This IPC only reads the authorized, previously published Storage
    // sidecar. Verify it actually made it into the device cache before
    // advertising offline availability, since cache retention is bounded.
    const result = await androidLyrics.read(id, false)
    const local = result.result ? await androidLyrics.read(id, true) : null
    if (!disposed) localStatus.value[id] = !result.result ? 'workLocalUnavailable' : local?.result ? 'workLocalReady' : 'workLocalNoCache'
  } catch {
    if (!disposed) localStatus.value[id] = 'workLocalFailed'
  } finally { if (!disposed) reading.value = undefined }
}
function visible() {
  if (!document.hidden) void refresh()
}
onMounted(() => {
  void refresh()
  timer = setInterval(visible, 5000)
  document.addEventListener('visibilitychange', visible)
})
onUnmounted(() => {
  disposed = true
  clearInterval(timer)
  document.removeEventListener('visibilitychange', visible)
})
defineExpose({ refresh })
</script>

<template>
  <section :class="$style.panel" :aria-label="sectionLabel" :aria-busy="loading">
    <p v-if="failed" role="alert" :class="$style.notice">
      {{ t(loaded ? 'androidDownloads.workStale' : 'downloadWorkUnavailable') }}
    </p>
    <p v-if="!loaded && !failed" role="status" :class="$style.notice">
      {{ t('downloadsLoading') }}
    </p>
    <p v-else-if="work && !work.enabled" role="status" :class="$style.notice">
      {{ t(isLyrics ? 'androidDownloads.workLyricsDisabled' : 'downloadWork_model_missing') }}
    </p>
    <template v-else-if="loaded">
      <div :class="$style.summary">
        <span>{{ t(isLyrics ? 'downloadDashboardChecked' : 'downloadWorkDone') }}</span>
        <div :class="$style.headline">
          <strong>{{ number(done) }} {{ t('downloadDashboardOf', { count: number(total) }) }}</strong>
          <span>{{ percent }}%</span>
        </div>
        <progress v-if="total" :value="done" :max="total" :aria-label="t('downloadWorkProgress', { done, total })" />
        <div :class="$style.metrics">
          <span v-if="isLyrics">{{ t('lyricsLibraryMissing') }}: {{ number(work?.missing ?? 0) }}</span>
          <span v-if="!isLyrics">{{ t('downloadWorkActive') }}: {{ number(active) }}</span>
          <span>{{ t('downloadDashboardWaiting') }}: {{ number(waiting) }}</span>
          <span v-if="work?.failed" :class="$style.error">{{ t('downloadDashboardErrors') }}: {{ number(work.failed) }}</span>
          <span v-if="work?.not_queued">{{ t('androidDownloads.workNotQueued') }}: {{ number(work.not_queued) }}</span>
        </div>
        <small>{{ t(isArtwork ? 'androidDownloads.workArtworkScope' : 'androidDownloads.workScope') }}</small>
      </div>
      <h2>{{ sectionLabel }}</h2>
      <p v-if="total > count" :class="$style.notice">
        {{ t('artworkQueueLimited', { count, total }) }}
      </p>
      <p v-if="!count" role="status" :class="$style.notice">
        {{ t(isArtwork ? 'artworkQueueEmpty' : 'downloadWork_idle') }}
      </p>
      <div v-for="row in work?.items ?? []" :key="row.recording_id" :class="[$style.row, { [$style.running]: row.phase === 'running' }]">
        <AndroidMobileCover :id="row.recording_id" kind="recording" :class="$style.cover" />
        <div :class="$style.details">
          <strong>{{ row.title }}</strong>
          <span>{{ [row.artist, duration(row.duration_ms)].filter(Boolean).join(' · ') }}</span>
          <p v-if="localStatus[row.recording_id]" :class="$style['row-note']" role="status">
            {{ t(`androidDownloads.${localStatus[row.recording_id]}`) }}
          </p>
        </div>
        <div :class="[$style.status, { [$style.ready]: row.phase === 'ready', [$style.error]: row.phase === 'failed' || row.phase === 'retry' }]">
          <span>{{ phaseLabel(row.phase) }}</span>
          <AudioLines v-if="row.phase === 'running'" :size="18" aria-hidden="true" />
          <Check v-else-if="row.phase === 'ready' && !isLyrics" :size="18" aria-hidden="true" />
          <CircleAlert v-else-if="row.phase === 'failed' || row.phase === 'retry'" :size="18" aria-hidden="true" />
          <UiIconButton
            v-if="isLyrics && row.phase === 'ready'" :label="t('androidDownloads.workLocalRead')" :busy="reading === row.recording_id"
            :disabled="!!reading" @click="readPublished(row.recording_id)"
          >
            <Download :size="18" />
          </UiIconButton>
        </div>
      </div>
      <div v-for="row in artwork?.items ?? []" :key="row.source_digest" :class="[$style.row, { [$style.running]: row.phase === 'processing' }]">
        <span :class="[$style.cover, $style['artwork-icon']]"><Image :size="21" aria-hidden="true" /></span>
        <div :class="$style.details">
          <strong :title="row.source_digest">{{ digest(row.source_digest) }}</strong>
          <span>SHA-256</span>
        </div>
        <div :class="[$style.status, { [$style.ready]: row.phase === 'ready', [$style.error]: row.phase === 'storage_unavailable' }]">
          <span>{{ artworkLabel(row.phase) }}</span>
          <Check v-if="row.phase === 'ready'" :size="18" aria-hidden="true" />
          <CircleAlert v-else-if="row.phase === 'storage_unavailable'" :size="18" aria-hidden="true" />
        </div>
      </div>
    </template>
    <UiButton v-if="failed" :disabled="loading" @click="refresh">
      {{ t('authRetry') }}
    </UiButton>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: grid;
  gap: 8px;
  min-inline-size: 0;
}

.summary, .row {
  border: var(--border-width) solid var(--glass-border, var(--color-border));
  border-radius: var(--radius-control);
  background: var(--workspace-surface, var(--color-surface));
  background-image: var(--fill-panel);
}

.summary {
  display: grid;
  gap: 8px;
  padding: 16px;
}

.summary > span, .summary small, .notice, .metrics {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.headline, .metrics {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 6px;
}

.headline strong {
  @include type.text-heading(section);
}

.headline span {
  color: var(--color-accent);

  @include type.text-weight(bold);
}

.summary progress {
  display: block;
  inline-size: 100%;
  block-size: 6px;
  border: 0;
  appearance: none;
  border-radius: var(--radius-pill);
  overflow: hidden;
  background: var(--color-field);
  accent-color: var(--color-accent);
}

.summary progress::-webkit-progress-bar {
  background: var(--color-field);
}

.summary progress::-webkit-progress-value {
  background: var(--color-accent);
}

.panel h2 {
  margin: 8px 0 0;

  @include type.text-heading(section);
}

.notice {
  margin: 0;
}

.row {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) minmax(72px, 34%);
  align-items: center;
  gap: 10px;
  min-block-size: 64px;
  padding: 8px;
}

.running {
  background: var(--color-hover);
  border-color: var(--color-accent);
}

.cover {
  inline-size: 44px;
  block-size: 44px;
  border-radius: var(--radius-artwork);
}

.artwork-icon {
  display: grid;
  place-items: center;
  background: var(--color-field);
  color: var(--color-iris);
}

.details {
  display: grid;
  gap: 2px;
  min-inline-size: 0;
}

.details strong, .details > span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.details strong {
  @include type.text-style(body);
  @include type.text-weight(bold);
}

.details > span, .row-note, .status {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.row-note {
  margin: 0;
  overflow-wrap: anywhere;
}

.status {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: 4px;
  overflow-wrap: anywhere;

  @include type.text-align-end;
  @include type.text-weight(semibold);
}

.status button {
  min-block-size: 48px;
  min-inline-size: 48px;
}

.status svg {
  flex: none;
}

.ready {
  color: var(--color-accent);
}

.error {
  color: var(--color-negative);
}
</style>
