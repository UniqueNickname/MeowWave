<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LyricsErrorCode, LyricsLine } from '../model/types'
import type { LyricsWorkspace } from '../model/useLyricsWorkspace'
import { computed, nextTick, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ workspace: LyricsWorkspace }>()
const emit = defineEmits<{ seek: [positionMs: number] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { text, error, loading, retry, autoScrollPaused, currentLine, format, seekSupported, seekByLine, pauseAutoScroll, resumeAutoScroll } = props.workspace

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
}, { flush: 'post', immediate: true })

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

onUnmounted(resume)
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
      <UiButton v-if="format === 'lrc' && autoScrollPaused" variant="ghost" @click="resume">
        {{ t('lyricsResumeScroll') }}
      </UiButton>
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
    </template>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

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

  @include type.text-style(lyrics);
}

.current {
  color: var(--color-accent);

  @include type.text-weight(semibold);
}

.seek-button {
  inline-size: 100%;
  justify-content: flex-start;
  color: inherit;

  @include type.text-align-start;

  white-space: normal;
  block-size: auto;
}
</style>
