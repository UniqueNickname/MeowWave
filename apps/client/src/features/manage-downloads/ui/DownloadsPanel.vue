<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem, DownloadStatus } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { cancelDownload, readDownloads, readDownloadStatus } from '../../../shared/platform'
import { discoverCatalog } from '../../../shared/platform/discovery'
import { readDownloadQueue, retryDownload, startDownload } from '../../../shared/platform/downloads'
import { notify, UiButton, UiPanel, UiTrackList } from '../../../shared/ui'
import DownloadTrackRow from './DownloadTrackRow.vue'

const props = defineProps<{ audioBusy: boolean; downloadBusy?: boolean; activeRecordingId?: string; playing?: boolean; albumQueue?: QueuedDownload[] }>()
const emit = defineEmits<{ play: [item: DownloadItem]; remove: [item: DownloadItem]; retryAlbum: [id: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<DownloadItem[]>([])
const status = ref<DownloadStatus | null>(null)
const queue = ref<QueuedDownload[]>([])
function sameTrack(a: QueuedDownload, b: QueuedDownload) {
  return (a.recording_id && a.recording_id === b.recording_id) || (a.discovery_id && a.discovery_id === b.discovery_id)
}
const jobs = computed(() => {
  const album = (props.albumQueue ?? []).filter(row => row.phase !== 'syncing'
    || !queue.value.some(item => sameTrack(row, item) && row.source_key === item.source_key))
  return [...album, ...queue.value.filter(item => !album.some(row => sameTrack(row, item)))]
})
const pending = computed(() => jobs.value.filter(item => !item.recording_id || item.recording_id !== status.value?.recording_id || ['failed', 'canceled', 'ready'].includes(status.value.phase)))
const visibleStatus = computed(() => status.value && !(status.value.phase === 'failed' && jobs.value.some(item => item.recording_id === status.value?.recording_id)) ? status.value : null)
const activeTitle = computed(() => jobs.value.find(item => item.recording_id === status.value?.recording_id)?.title
  ?? items.value.find(item => item.recording_id === status.value?.recording_id)?.title)
const error = ref(false)
const retrying = ref<string>()
const reported = new Set<string>()
const recovered = new Set<string>()
let recovering = false
let timer: ReturnType<typeof setInterval> | undefined
let disposed = false
let refreshing = false

// Older downloads may have only the exact source hint. Recover their display
// data without opening audio, and never retry the same item on every poll.
async function recoverMetadata() {
  if (recovering || disposed) return
  const item = items.value.find(item => item.recovery_query && !recovered.has(item.recording_id))
  if (!item?.recovery_query) return
  recovered.add(item.recording_id)
  recovering = true
  try {
    await discoverCatalog({ q: item.recovery_query, scope: 'recording' })
  } catch {
    // Optional metadata can be recovered when the search is available again.
  } finally {
    recovering = false
  }
}

async function refresh() {
  if (refreshing) return
  refreshing = true
  try {
    const [next, job, queued] = await Promise.all([readDownloads(), readDownloadStatus(), readDownloadQueue()])
    if (!disposed) {
      items.value = next ?? []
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
      void recoverMetadata()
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

async function retry(item?: QueuedDownload) {
  if (item && props.albumQueue?.some(row => row.operation_id === item.operation_id)) {
    emit('retryAlbum', item.operation_id)
    return
  }
  const id = item?.operation_id ?? status.value?.recording_id
  if (!id || retrying.value) return
  retrying.value = id
  try {
    if (item) await retryDownload(item.operation_id)
    else await startDownload(id)
  } catch {
    notify.error(t('downloadListFailed'))
  } finally {
    retrying.value = undefined
    await refresh()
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
      <strong v-if="activeTitle">{{ activeTitle }}</strong>
      <strong>{{ t('downloadPhase', { phase: t(`download_${visibleStatus.phase}`) }) }}</strong>
      <span>{{ t('downloadBytes', { size: size(visibleStatus.bytes) }) }}</span>
      <span v-if="visibleStatus.error" role="alert">{{ t('downloadErrorCode', { code: visibleStatus.error }) }}</span>
      <UiButton v-if="['resolving', 'downloading', 'verifying'].includes(visibleStatus.phase)" id="cancel-active-download" variant="ghost" @click="cancel">
        {{ t('downloadCancel') }}
      </UiButton>
      <UiButton v-if="visibleStatus.phase === 'failed'" variant="ghost" :disabled="Boolean(retrying) || downloadBusy" @click="retry()">
        {{ t('downloadRetry') }}
      </UiButton>
    </div>
    <ul v-if="pending.length" :class="$style.items" aria-live="polite">
      <li v-for="item in pending" :key="item.operation_id" :class="$style.job">
        <strong>{{ item.title }}</strong>
        <span>{{ t(`download_${item.phase}`) }}</span>
        <span v-if="item.error" role="status">{{ t('downloadErrorCode', { code: item.error }) }}</span>
        <UiButton v-if="item.phase === 'retry'" variant="ghost" :disabled="Boolean(retrying)" @click="retry(item)">
          {{ t('downloadRetry') }}
        </UiButton>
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
        <DownloadTrackRow
          :item="item" :position="index + 1" :active="activeRecordingId === item.recording_id" :playing="playing"
          :audio-busy="audioBusy" :download-busy="downloadBusy" @play="emit('play', item)" @remove="emit('remove', item)"
        />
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
