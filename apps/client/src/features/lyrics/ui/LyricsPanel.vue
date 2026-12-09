<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LyricsErrorCode, LyricsLine } from '../model/types'
import { computed, nextTick, ref, toRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useLyricsWorkspace } from '../model/useLyricsWorkspace'

const props = defineProps<{
  query: { title: string; artist: string; album?: string; duration_ms?: number; external_id?: string }
  position: { position_ms: number; duration_ms?: number; user_offset_ms: number }
}>()

const emit = defineEmits<{ seek: [positionMs: number] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { text, error, offlineCached, autoScrollPaused, currentLine, format, seekSupported, autoScrollTarget, seekByLine, pauseAutoScroll, resumeAutoScroll } = useLyricsWorkspace(props.query, toRef(props, 'position'))

const errorKeys: Record<LyricsErrorCode, keyof Messages> = {
  LYRICS_UNAVAILABLE: 'lyricsErrorUnavailable',
  LYRICS_FORMAT_UNSUPPORTED: 'lyricsErrorFormatUnsupported',
  LYRICS_CACHE_EXPIRED: 'lyricsErrorCacheExpired',
  LYRICS_LICENSE_DENIED: 'lyricsErrorLicenseDenied',
  LYRICS_PROVIDER_DISABLED: 'lyricsErrorProviderDisabled',
}

const errorKey = computed(() => error.value ? errorKeys[error.value] : null)
const lines = computed(() => text.value?.lines ?? [])
const scrollRef = ref<HTMLDivElement>()

// Follow the selected row after Vue has rendered it.
watch([autoScrollTarget, autoScrollPaused], async () => {
  if (autoScrollPaused.value) return
  await nextTick()
  if (autoScrollPaused.value) return
  scrollRef.value?.querySelector('[aria-current="true"]')?.scrollIntoView?.({ block: 'nearest' })
})

// Manual scrolling: pause auto-scroll when the user scrolls manually.
function onManualScroll() {
  const container = scrollRef.value
  if (!container) return
  // Pause auto-scroll and hold the manual offset.
  pauseAutoScroll(container.scrollTop)
}

// Resume auto-scroll when the manual scroll settles.
function onScrollSettle() {
  resumeAutoScroll()
}

// Seek by click: position the playback at the clicked line's timestamp.
function seekLine(line: LyricsLine) {
  emit('seek', seekByLine(line))
}
</script>

<template>
  <section :class="$style.panel" :aria-label="t('lyricsPanel')">
    <p>{{ t('lyricsDescription') }}</p>
    <div v-if="errorKey" :class="$style.error" role="alert">
      {{ t(errorKey) }}
    </div>
    <div v-else-if="!text" :class="$style.empty" role="status">
      {{ t('lyricsEmpty') }}
    </div>
    <div v-else ref="scrollRef" :class="$style.scroll" @wheel.passive="onManualScroll" @touchmove.passive="onManualScroll" @scrollend="onScrollSettle">
      <ul :class="$style.lines">
        <li v-for="(line, index) in lines" :key="index" :class="$style.line" :aria-current="line === currentLine ? 'true' : undefined">
          {{ line.text }}
          <span v-if="line.timestamp_ms != null" :class="$style.timestamp">{{ line.timestamp_ms }}</span>
        </li>
      </ul>
      <div v-if="currentLine" :class="$style.current">
        {{ currentLine.text }}
      </div>
    </div>
    <div v-if="seekSupported" :class="$style.seek">
      <button v-for="(line, index) in lines" :key="index" :class="$style['seek-button']" @click="seekLine(line)">
        {{ t('lyricsSeekLine') }}
      </button>
    </div>
    <div v-if="offlineCached" :class="$style.offline">
      {{ t('lyricsOfflineCached') }}
    </div>
    <div v-if="format" :class="$style.format">
      {{ t(format === 'lrc' ? 'lyricsFormatLrc' : 'lyricsFormatPlain') }}
    </div>
  </section>
</template>

<style module lang="scss">
.panel {
  display: flex;
  flex-direction: column;
  gap: var(--space-md);
}

.error {
  color: var(--color-error);
}

.empty {
  color: var(--color-text-secondary);
}

.scroll {
  overflow-y: auto;
  max-inline-size: min(100%, 36rem);
  max-block-size: 24rem;
}

.lines {
  display: flex;
  flex-direction: column;
  gap: var(--space-xs);
}

.line {
  color: var(--color-text-primary);
}

.timestamp {
  color: var(--color-text-muted);
  font-size: 0.78rem;
}

.current {
  color: var(--color-accent);
  font-weight: 600;
}

.seek {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.seek-button {
  padding: var(--space-xs);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);
}

.offline {
  color: var(--color-text-secondary);
}

.format {
  color: var(--color-text-muted);
  font-size: 0.78rem;
}
</style>
