<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { BackgroundArtworkQueue } from '../../../shared/platform'
import { Image } from '@lucide/vue'
import { onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { readBackgroundArtworkQueue } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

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
  <section :class="$style.panel" :aria-label="t('downloadsTab_artwork')">
    <div :class="$style.summary">
      <header :class="$style.header">
        <h2>{{ t('artworkQueueTitle') }}</h2>
        <UiButton variant="ghost" :disabled="refreshing" @click="refresh">
          {{ t('downloadsRefresh') }}
        </UiButton>
      </header>
      <p v-if="unavailable" role="alert">
        {{ t('downloadWorkUnavailable') }}
      </p>
      <p v-else-if="!queue" role="status">
        {{ t('downloadsLoading') }}
      </p>
      <template v-else-if="queue.server">
        <div :class="$style.metrics">
          <div><span>{{ t('downloadWorkDone') }}</span><strong>{{ queue.server.ready }}</strong></div>
          <div><span>{{ t('artworkQueue_processing') }}</span><strong>{{ queue.server.active }}</strong></div>
          <div><span>{{ t('downloadWorkRemaining') }}</span><strong>{{ queue.server.total - queue.server.ready - queue.server.active }}</strong></div>
        </div>
        <p v-if="!queue.server.total" role="status">
          {{ t('artworkQueueEmpty') }}
        </p>
      </template>
    </div>
    <div v-if="queue?.server?.items.length && !unavailable" :class="$style.group">
      <p v-if="queue.server.total > queue.server.items.length" :class="$style.metadata">
        {{ t('artworkQueueLimited', { count: queue.server.items.length, total: queue.server.total }) }}
      </p>
      <ul :class="$style.items">
        <li v-for="item in queue.server.items" :key="item.source_digest">
          <div :class="$style.cover">
            <Image :size="24" aria-hidden="true" />
          </div>
          <div :class="$style.details">
            <strong :class="$style.digest" :title="item.source_digest">{{ t('artworkQueueItem', { id: item.source_digest.slice(0, 12) }) }}</strong>
            <time :class="$style.metadata" :datetime="new Date(item.requested_at).toISOString()">{{ date(item.requested_at) }}</time>
            <span :class="[$style.status, item.phase === 'processing' && $style.active]">{{ t(`artworkQueue_${item.phase}`) }}</span>
            <progress v-if="item.phase === 'processing'" :aria-label="t('artworkQueue_processing')" />
          </div>
        </li>
      </ul>
    </div>
    <div v-if="queue?.local_total" :class="$style.group">
      <h3>{{ t('artworkQueueLocal', { count: queue.local_total }) }}</h3>
      <p :class="$style.metadata">
        {{ t('artworkQueueLocalHint') }}
      </p>
      <p v-if="queue.local_total > queue.local_items.length" :class="$style.metadata">
        {{ t('artworkQueueLimited', { count: queue.local_items.length, total: queue.local_total }) }}
      </p>
      <ul :class="$style.items">
        <li v-for="item in queue.local_items" :key="item.recording_id">
          <div :class="$style.cover">
            <Image :size="24" aria-hidden="true" />
          </div>
          <div :class="$style.details">
            <strong :class="$style.digest">{{ item.title }}</strong>
            <span :class="$style.status">{{ t('artworkQueueLocalWaiting') }}</span>
          </div>
        </li>
      </ul>
    </div>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel, .summary, .group, .details {
  display: grid;
  min-inline-size: 0;
  gap: var(--space-md);
}

.summary, .group {
  padding: var(--space-md);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-panel);
}

.header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
}

.header h2, .summary p, .group p, .group h3 {
  margin: 0;
}

.metrics {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 8rem), 1fr));
  gap: var(--space-sm);
}

.metrics div {
  display: grid;
  gap: var(--space-xs);
  padding: var(--space-sm);
  border-radius: var(--radius-control);
  background: var(--color-field);
}

.metrics span, .metadata {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.metrics strong {
  @include type.text-style(title);
  @include type.text-tabular;
}

.items {
  list-style: none;
  padding: 0;
  margin: 0;
}

.items li {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  gap: var(--space-md);
  align-items: start;
  padding: var(--space-sm);
}

.items li + li {
  border-block-start: var(--border-width) solid var(--color-panel-border);
}

.cover {
  display: grid;
  place-items: center;
  inline-size: var(--control-size);
  aspect-ratio: 1;
  border-radius: var(--radius-control);
  color: var(--color-text-secondary);
  background: var(--color-field);
}

.details {
  gap: var(--space-xs);
}

.digest {
  overflow-wrap: anywhere;
}

.status {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.active {
  color: var(--color-accent);
}

.details progress {
  inline-size: min(100%, 5rem);
  accent-color: var(--color-accent);
}
</style>
