<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { BackgroundArtworkQueue } from '../../../shared/platform'
import { Check, CircleAlert, Image } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { readBackgroundArtworkQueue } from '../../../shared/platform'
import DownloadDashboardLayout from './DownloadDashboardLayout.vue'
import summary from './DownloadDashboardSummary.module.scss'

const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const queue = ref<BackgroundArtworkQueue>()
const unavailable = ref(false)
const refreshing = ref(false)
let disposed = false
let timer: ReturnType<typeof setInterval>

async function refresh() {
  if (refreshing.value || disposed) return
  refreshing.value = true
  try {
    const result = await readBackgroundArtworkQueue()
    if (!disposed) {
      queue.value = result
      unavailable.value = result.server === null
    }
  } catch {
    if (!disposed) {
      unavailable.value = true
      queue.value = undefined
    }
  } finally {
    if (!disposed) refreshing.value = false
  }
}

defineExpose({ refresh })
const waitingStages = ['queued', 'waiting_original', 'storage_unavailable'] as const
const breakdown = computed(() => waitingStages.map(phase => ({
  phase, count: queue.value?.server?.items.filter(item => item.phase === phase).length ?? 0,
})))
const waitingCount = computed(() => Math.max(0, (queue.value?.server?.total ?? 0) - (queue.value?.server?.ready ?? 0) - (queue.value?.server?.active ?? 0)))
function shortDigest(value: string) {
  return `${value.slice(0, 8)}…${value.slice(-8)}`
}
function date(ms: number) {
  return new Date(ms).toLocaleString(locale.value, { dateStyle: 'short', timeStyle: 'short' })
}

onMounted(() => {
  void refresh()
  timer = setInterval(() => { if (!document.hidden) void refresh() }, 5000)
})
onUnmounted(() => {
  disposed = true
  clearInterval(timer)
})
</script>

<template>
  <DownloadDashboardLayout
    :title="t('downloadDashboardWorkArtwork')" :caption="t('downloadDashboardCommonQueue')"
    :column-names="[t('downloadDashboardArtwork'), t('downloadDashboardRequested'), t('downloadDashboardState')]"
    :summary-title="t('downloadDashboardStorageSummary')"
  >
    <p v-if="unavailable" role="alert" :class="$style.notice">
      {{ t('downloadWorkUnavailable') }}
    </p>
    <p v-else-if="!queue" role="status">
      {{ t('downloadsLoading') }}
    </p>
    <template v-else-if="queue.server">
      <p v-if="!queue.server.total" role="status">
        {{ t('artworkQueueEmpty') }}
      </p>
      <p v-if="queue.server.total > queue.server.items.length" :class="$style.metadata">
        {{ t('artworkQueueLimited', { count: queue.server.items.length, total: queue.server.total }) }}
      </p>
      <ul :class="$style.items">
        <li v-for="item in queue.server.items" :key="item.source_digest" :class="[$style.row, item.phase === 'processing' && $style.active]">
          <div :class="$style.identity">
            <div :class="$style.cover">
              <Image :size="21" aria-hidden="true" />
            </div>
            <div :class="$style.details">
              <strong :class="$style.digest" :title="item.source_digest">{{ shortDigest(item.source_digest) }}</strong>
              <span :class="$style.metadata">SHA-256</span>
            </div>
          </div>
          <time :class="$style.source" :datetime="new Date(item.requested_at).toISOString()">{{ date(item.requested_at) }}</time>
          <div :class="[$style.status, item.phase === 'storage_unavailable' && $style.error, ['ready', 'processing'].includes(item.phase) && $style.accent]">
            <Check v-if="item.phase === 'ready'" :size="19" aria-hidden="true" />
            <CircleAlert v-else-if="item.phase === 'storage_unavailable'" :size="19" aria-hidden="true" />
            <span v-else :class="$style.dot" aria-hidden="true" />
            <span>{{ t(`artworkQueue_${item.phase}`) }}</span>
          </div>
        </li>
      </ul>
    </template>
    <div v-if="queue?.local_total" :class="$style.group">
      <h3>{{ t('artworkQueueLocal', { count: queue.local_total }) }}</h3>
      <p :class="$style.metadata">
        {{ t('artworkQueueLocalHint') }}
      </p>
      <p v-if="queue.local_total > queue.local_items.length" :class="$style.metadata">
        {{ t('artworkQueueLimited', { count: queue.local_items.length, total: queue.local_total }) }}
      </p>
      <ul :class="$style.items">
        <li v-for="item in queue.local_items" :key="item.recording_id" :class="$style.row">
          <div :class="$style.identity">
            <div :class="$style.cover">
              <Image :size="21" aria-hidden="true" />
            </div>
            <strong :class="$style.digest">{{ item.title }}</strong>
          </div>
          <div :class="$style.source" aria-hidden="true">
            —
          </div>
          <span :class="$style.status"><span :class="$style.dot" aria-hidden="true" />{{ t('artworkQueueLocalWaiting') }}</span>
        </li>
      </ul>
    </div>
    <template #summary>
      <template v-if="queue?.server && !unavailable">
        <div :class="summary.section">
          <span :class="summary.label">{{ t('downloadWorkDone') }}</span>
          <div :class="summary.headline">
            <strong>{{ queue.server.ready.toLocaleString(locale) }}</strong>
            <span>{{ t('downloadDashboardOf', { count: queue.server.total.toLocaleString(locale) }) }}</span>
          </div>
          <progress v-if="queue.server.total" :class="summary.progress" :value="queue.server.ready" :max="queue.server.total" :aria-label="t('downloadWorkProgress', { done: queue.server.ready, total: queue.server.total })" />
        </div>
        <div :class="[summary.section, summary.metrics]">
          <div><span>{{ t('artworkQueue_processing') }}</span><strong>{{ queue.server.active }}</strong></div>
          <div><span>{{ t('downloadDashboardWaiting') }}</span><strong>{{ waitingCount }}</strong></div>
        </div>
        <div :class="summary.section">
          <h3>{{ t('downloadDashboardWaiting') }}</h3>
          <small v-if="queue.server.total > queue.server.items.length">{{ t('downloadDashboardSample') }}</small>
          <div v-for="entry in breakdown" :key="entry.phase" :class="$style.breakdown">
            <span>{{ t(`artworkQueue_${entry.phase}`) }}</span>
            <progress :class="[summary.progress, entry.phase === 'waiting_original' && summary.iris, entry.phase === 'storage_unavailable' && $style['error-progress']]" :value="entry.count" :max="Math.max(1, queue.server.items.length)" :aria-label="t(`artworkQueue_${entry.phase}`)" />
            <strong>{{ entry.count }}</strong>
          </div>
        </div>
      </template>
      <p v-else :class="summary.detail">
        {{ t(unavailable ? 'downloadWorkUnavailable' : 'downloadsLoading') }}
      </p>
    </template>
  </DownloadDashboardLayout>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.notice {
  color: var(--color-error);
}

.group {
  min-inline-size: 0;
  display: grid;
  gap: var(--space-sm);
  padding-block-start: var(--space-sm);
}

.group h3, .group p, .notice {
  margin: 0;
}

.items {
  padding: 0;
  margin: 0;
  list-style: none;
}

.row {
  display: grid;
  min-inline-size: 0;
  grid-template-columns: minmax(0, 35%) minmax(0, 21%) minmax(0, 1fr);
  align-items: center;
  gap: var(--space-sm);
  min-block-size: 4.5rem;
  padding: 0.625rem var(--space-xs);
  border: var(--border-width) solid transparent;
  border-radius: var(--ag-row-radius, var(--radius-control));
}

.row + .row {
  border-block-start-color: var(--glass-border);
}

.active {
  border-color: var(--glass-border);
  background: var(--ag-row-active, var(--color-elevated));
}

.identity {
  display: flex;
  align-items: center;
  min-inline-size: 0;
  gap: 0.875rem;
}

.cover {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: 3.125rem;
  aspect-ratio: 1;
  border-radius: 0.625rem;
  background: var(--ag-control-fill, var(--color-field));
  color: var(--color-iris);
}

.details {
  min-inline-size: 0;
  display: grid;
  gap: 0.0625rem;
}

.digest {
  overflow-wrap: anywhere;

  @include type.text-style(track-title);
  @include type.text-weight(extra-bold);
}

.metadata, .source {
  color: var(--color-text-secondary);
  overflow-wrap: anywhere;

  @include type.text-style(body);
}

.status {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  color: var(--color-text-secondary);
  overflow-wrap: anywhere;

  @include type.text-style(body);
  @include type.text-weight(bold);
}

.status svg {
  flex: none;
}

.dot {
  flex: none;
  inline-size: 0.5rem;
  block-size: 0.5rem;
  margin-inline: 0.3rem;
  border-radius: var(--radius-pill);
  background: currentcolor;
}

.active .dot {
  box-shadow: 0 0 0 0.35rem color-mix(in srgb, currentcolor 18%, transparent);
}

.accent {
  color: var(--color-accent);
}

.error, .error-progress {
  color: var(--color-error);
}

.breakdown {
  display: grid;
  grid-template-columns: minmax(0, 1.15fr) minmax(3rem, 1fr) auto;
  align-items: center;
  gap: var(--space-sm);
  min-block-size: 2rem;
}

.breakdown span {
  color: var(--color-text-secondary);

  @include type.text-style(body);
}

@container (max-width: 39rem) {
  .row {
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-xs);
    padding-inline: var(--space-sm);
  }

  .source, .status {
    margin-inline-start: 4rem;
  }
}
</style>
