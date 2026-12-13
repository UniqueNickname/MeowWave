<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LyricsErrorCode, LyricsLine, LyricsPositionSubscription, LyricsQuery } from '../model/types'
import { computed, nextTick, onUnmounted, ref, toRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'
import { useLyricsWorkspace } from '../model/useLyricsWorkspace'

const props = defineProps<{ query?: LyricsQuery; position: LyricsPositionSubscription }>()
const emit = defineEmits<{ seek: [positionMs: number]; offset: [milliseconds: number] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { text, error, loading, retry, offlineCached, autoScrollPaused, currentLine, format, seekSupported, seekByLine, pauseAutoScroll, resumeAutoScroll } = useLyricsWorkspace(toRef(props, 'query'), toRef(props, 'position'))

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
let resumeTimer: ReturnType<typeof setTimeout> | undefined

watch([currentLine, autoScrollPaused], async () => {
  if (autoScrollPaused.value || format.value !== 'lrc') return
  await nextTick()
  if (autoScrollPaused.value) return
  const container = scrollRef.value
  const current = container?.querySelector<HTMLElement>('[aria-current="true"]')
  if (!container || !current) return
  const bounds = container.getBoundingClientRect()
  const row = current.getBoundingClientRect()
  if (row.top < bounds.top || row.bottom > bounds.bottom) {
    container.scrollTop += row.top - bounds.top - (container.clientHeight - row.height) / 2
  }
}, { flush: 'post' })

function resume() {
  clearTimeout(resumeTimer)
  resumeAutoScroll()
}

function onManualScroll() {
  pauseAutoScroll(scrollRef.value?.scrollTop ?? 0)
  clearTimeout(resumeTimer)
  resumeTimer = setTimeout(resume, 4000)
}

function seekLine(line: LyricsLine) {
  if (!seekSupported.value || line.timestamp_ms == null) return
  resume()
  emit('seek', seekByLine(line))
}

function changeOffset(event: Event) {
  const value = (event.target as HTMLInputElement).valueAsNumber
  if (Number.isFinite(value)) emit('offset', Math.max(-60_000, Math.min(60_000, Math.round(value))))
}

onUnmounted(() => clearTimeout(resumeTimer))
</script>

<template>
  <section id="lyrics-panel" :class="$style.panel" :aria-label="t('lyricsPanel')">
    <p v-if="loading" role="status">
      {{ t('lyricsLoading') }}
    </p>
    <div v-else-if="errorKey" :class="$style.error">
      <p role="alert">
        {{ t(errorKey) }}
      </p>
      <UiButton variant="ghost" @click="retry">
        {{ t('lyricsRetry') }}
      </UiButton>
    </div>
    <p v-else-if="!text" role="status">
      {{ t('lyricsEmpty') }}
    </p>
    <template v-else>
      <div v-if="format === 'lrc'" :class="$style.toolbar">
        <label>
          {{ t('lyricsOffset') }}
          <input type="number" min="-60000" max="60000" step="100" :value="position.user_offset_ms" @change="changeOffset">
        </label>
        <UiButton v-if="autoScrollPaused" variant="ghost" @click="resume">
          {{ t('lyricsResumeScroll') }}
        </UiButton>
      </div>
      <div ref="scrollRef" :class="$style.scroll" tabindex="0" @wheel.passive="onManualScroll" @touchmove.passive="onManualScroll" @pointerdown="onManualScroll" @keydown="onManualScroll">
        <ul :class="$style.lines">
          <li v-for="(line, index) in lines" :key="index" :class="[$style.line, { [$style.current]: format === 'lrc' && line === currentLine }]" :aria-current="format === 'lrc' && line === currentLine ? 'true' : undefined">
            <UiButton v-if="seekSupported && line.timestamp_ms != null" variant="ghost" :class="$style['seek-button']" @click="seekLine(line)">
              {{ line.text }}
            </UiButton>
            <span v-else>{{ line.text }}</span>
          </li>
        </ul>
      </div>
      <div :class="$style.toolbar">
        <span>{{ t(format === 'lrc' ? 'lyricsFormatLrc' : 'lyricsFormatPlain') }}</span>
        <span v-if="offlineCached">{{ t('lyricsOfflineCached') }}</span>
      </div>
    </template>
  </section>
</template>

<style module lang="scss">
.panel {
  display: flex;
  flex-direction: column;
  gap: var(--space-sm);
  flex: 1;
  min-block-size: 0;
  min-inline-size: 0;
  padding: var(--space-sm);
  color: var(--color-text-secondary);
}

.error {
  color: var(--color-error);
}

.toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}

.scroll {
  overflow-y: auto;
  flex: 1;
  min-block-size: 0;
  overflow-wrap: anywhere;
}

.lines {
  display: flex;
  flex-direction: column;
  gap: var(--space-xs);
  margin: 0;
  padding: 0;
  list-style: none;
}

.line {
  color: var(--color-text-secondary);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  font-size: 1.125rem;
  line-height: 1.6;
}

.current {
  color: var(--color-accent);
  font-weight: 600;
}

.seek-button {
  inline-size: 100%;
  justify-content: flex-start;
  color: inherit;
  text-align: start;
  white-space: normal;
  block-size: auto;
}
</style>
