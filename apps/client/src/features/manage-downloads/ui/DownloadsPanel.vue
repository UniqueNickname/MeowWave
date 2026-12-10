<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem, DownloadStatus } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { cancelDownload, readDownloads, readDownloadStatus } from '../../../shared/platform'
import { readDownloadQueue } from '../../../shared/platform/downloads'
import { UiButton, UiPanel, UiTrackRow } from '../../../shared/ui'

defineProps<{ audioBusy: boolean }>()
const emit = defineEmits<{ play: [item: DownloadItem] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<DownloadItem[]>([])
const status = ref<DownloadStatus | null>(null)
const queue = ref<QueuedDownload[]>([])
const pending = computed(() => queue.value.filter(item => !item.recording_id || item.recording_id !== status.value?.recording_id || ['failed', 'canceled', 'ready'].includes(status.value.phase)))
const error = ref(false)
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
    <div v-if="status" :class="$style.job" role="status">
      <strong>{{ t('downloadPhase', { phase: t(`download_${status.phase}`) }) }}</strong>
      <span>{{ t('downloadBytes', { size: size(status.bytes) }) }}</span>
      <span v-if="status.error" role="alert">{{ t('downloadErrorCode', { code: status.error }) }}</span>
      <UiButton v-if="['resolving', 'downloading', 'verifying'].includes(status.phase)" id="cancel-active-download" variant="ghost" @click="cancel">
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
    <ul v-else-if="items.length" :class="$style.items">
      <li v-for="item in items" :key="item.recording_id">
        <UiTrackRow
          :title="item.title" :subtitle="t('downloadBytes', { size: size(item.size_bytes) })"
          :play-label="t('downloadPlayTrack', { title: item.title })" :disabled="audioBusy"
          @play="emit('play', item)"
        />
      </li>
    </ul>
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
