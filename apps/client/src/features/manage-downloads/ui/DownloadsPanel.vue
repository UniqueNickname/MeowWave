<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem, DownloadStatus } from '../../../shared/platform'
import { onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { cancelDownload, readDownloads, readDownloadStatus } from '../../../shared/platform'
import { UiButton, UiPanel } from '../../../shared/ui'

defineProps<{ audioBusy: boolean }>()
const emit = defineEmits<{ play: [item: DownloadItem] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<DownloadItem[]>([])
const status = ref<DownloadStatus | null>(null)
const error = ref(false)
let timer: ReturnType<typeof setInterval> | undefined
let disposed = false
let refreshing = false

async function refresh() {
  if (refreshing) return
  refreshing = true
  try {
    const [next, job] = await Promise.all([readDownloads(), readDownloadStatus()])
    if (!disposed) {
      items.value = next
      status.value = job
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
      <UiButton v-if="['resolving', 'downloading', 'verifying'].includes(status.phase)" id="cancel-active-download" variant="ghost" @click="cancel">
        {{ t('downloadCancel') }}
      </UiButton>
    </div>
    <p v-if="error" role="alert">
      {{ t('downloadListFailed') }}
    </p>
    <p v-else-if="!items.length">
      {{ t('downloadEmpty') }}
    </p>
    <ul v-else :class="$style.items">
      <li v-for="item in items" :key="item.recording_id">
        <div :class="$style.track">
          <strong>{{ item.title }}</strong>
          <span>{{ t('downloadBytes', { size: size(item.size_bytes) }) }}</span>
        </div>
        <UiButton :disabled="audioBusy" :aria-label="t('downloadPlayTrack', { title: item.title })" @click="emit('play', item)">
          {{ t('downloadPlay') }}
        </UiButton>
      </li>
    </ul>
  </UiPanel>
</template>

<style module lang="scss">
.panel {
  display: grid;
  gap: var(--space-md);
}

.job,
.track {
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

.items li {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-md);
  padding-block: var(--space-sm);
  border-block-end: 1px solid var(--color-panel-border);
}

.track {
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.track span {
  color: var(--color-text-secondary);
}
</style>
