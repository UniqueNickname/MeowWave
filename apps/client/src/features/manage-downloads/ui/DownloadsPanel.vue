<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem, DownloadStatus } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { cancelDownload, readDownloads, readDownloadStatus } from '../../../shared/platform'
import { readDownloadQueue } from '../../../shared/platform/downloads'
import { notify, UiButton, UiPanel, UiTrackList, UiTrackRow } from '../../../shared/ui'
import TrackDownloadButton from './TrackDownloadButton.vue'

defineProps<{ audioBusy: boolean; downloadBusy?: boolean; activeRecordingId?: string; playing?: boolean }>()
const emit = defineEmits<{ play: [item: DownloadItem]; remove: [item: DownloadItem] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<DownloadItem[]>([])
const status = ref<DownloadStatus | null>(null)
const queue = ref<QueuedDownload[]>([])
const pending = computed(() => queue.value.filter(item => !item.recording_id || item.recording_id !== status.value?.recording_id || ['failed', 'canceled', 'ready'].includes(status.value.phase)))
const visibleStatus = computed(() => status.value && !(status.value.phase === 'failed' && queue.value.some(item => item.recording_id === status.value?.recording_id && item.error)) ? status.value : null)
const error = ref(false)
const reported = new Set<string>()
let timer: ReturnType<typeof setInterval> | undefined
let disposed = false
let refreshing = false

async function refresh() {
  if (refreshing) return
  refreshing = true
  try {
    const [next, job, queued] = await Promise.all([readDownloads(), readDownloadStatus(), readDownloadQueue()])
    if (!disposed) {
      items.value = next
      status.value = job
      queue.value = queued ?? []
      const failures = queue.value.filter(item => item.error).map(item => ({ id: item.operation_id, title: item.title, code: item.error }))
      if (job?.error && !failures.some(item => queue.value.some(row => row.operation_id === item.id && row.recording_id === job.recording_id))) failures.push({ id: job.recording_id, title: '', code: job.error })
      const current = new Set<string>()
      for (const failure of failures) {
        const key = `${failure.id}:${failure.code}`
        current.add(key)
        if (!reported.has(key)) notify.error([failure.title, t('downloadErrorCode', { code: failure.code })].filter(Boolean).join(' — '))
      }
      reported.clear()
      for (const key of current) reported.add(key)
      error.value = false
    }
  } catch {
    if (!disposed) error.value = true
  } finally {
    refreshing = false
  }
}

async function cancel() {
  if (!status.value) return
  try {
    await cancelDownload(status.value.recording_id)
    await refresh()
  } catch {
    if (!disposed) error.value = true
  }
}

function size(bytes: number) {
  return (bytes / (1024 * 1024)).toFixed(1)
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
  <UiPanel id="downloads-panel" :class="$style.panel">
    <div v-if="visibleStatus" :class="$style.job" role="status">
      <strong>{{ t('downloadPhase', { phase: t(`download_${visibleStatus.phase}`) }) }}</strong>
      <span>{{ t('downloadBytes', { size: size(visibleStatus.bytes) }) }}</span>
      <span v-if="visibleStatus.error" role="alert">{{ t('downloadErrorCode', { code: visibleStatus.error }) }}</span>
      <UiButton v-if="['resolving', 'downloading', 'verifying'].includes(visibleStatus.phase)" id="cancel-active-download" variant="ghost" @click="cancel">
        {{ t('downloadCancel') }}
      </UiButton>
    </div>
    <ul v-if="pending.length" :class="$style.items" aria-live="polite">
      <li v-for="item in pending" :key="item.operation_id" :class="$style.job">
        <strong>{{ item.title }}</strong>
        <span>{{ t(`download_${item.phase}`) }}</span>
        <span v-if="item.error" role="status">{{ t('downloadErrorCode', { code: item.error }) }}</span>
      </li>
    </ul>
    <p v-if="error" role="alert">
      {{ t('downloadListFailed') }}
    </p>
    <p v-else-if="!items.length && !pending.length && !status">
      {{ t('downloadEmpty') }}
    </p>
    <UiTrackList v-else-if="items.length">
      <li v-for="(item, index) in items" :key="item.recording_id">
        <UiTrackRow
          :title="item.title" :position="index + 1" :active="activeRecordingId === item.recording_id" :playing="playing"
          :duration="`${Math.floor(item.duration_ms / 60000)}:${String(Math.floor(item.duration_ms / 1000) % 60).padStart(2, '0')}`" :subtitle="t('downloadBytes', { size: size(item.size_bytes) })"
          :play-label="t('downloadPlayTrack', { title: item.title })" :disabled="audioBusy"
          @play="emit('play', item)"
        >
          <template #actions>
            <TrackDownloadButton compact :title="item.title" downloaded :disabled="audioBusy || downloadBusy" @download="emit('remove', item)" />
          </template>
        </UiTrackRow>
      </li>
    </UiTrackList>
  </UiPanel>
</template>

<style module lang="scss">
.panel {
  display: grid;
  gap: var(--space-md);
}

.job {
  display: grid;
  gap: var(--space-xs);
}

.items {
  display: grid;
  gap: var(--space-sm);
  padding: 0;
  margin: 0;
  list-style: none;
}

</style>
