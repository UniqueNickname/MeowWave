<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LyricsErrorCode, LyricsLine } from '../model/types'
import type { LyricsWorkspace } from '../model/useLyricsWorkspace'
import { LoaderCircle } from '@lucide/vue'
import { computed, nextTick, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ workspace: LyricsWorkspace; expanded?: boolean }>()
const emit = defineEmits<{ seek: [positionMs: number] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { text, error, loading, retry, autoScrollPaused, currentLine, format, seekSupported, seekByLine, pauseAutoScroll, resumeAutoScroll, timingOffset, timingStepMs, adjustTiming, resetTiming } = props.workspace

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
const timingValue = computed(() => t('lyricsTimingValue', { value: timingOffset.value > 0 ? `+${timingOffset.value}` : timingOffset.value }))
let resumeTimer: ReturnType<typeof setTimeout> | undefined

watch([scrollRef, currentLine, format, autoScrollPaused], async () => {
  if (autoScrollPaused.value || format.value !== 'lrc') return
  await nextTick()
  if (autoScrollPaused.value) return
  const container = scrollRef.value
  const current = container?.querySelector<HTMLElement>('[aria-current="true"]')
  if (!container || !current) return
  const bounds = container.getBoundingClientRect()
  const row = current.getBoundingClientRect()
  const target = container.scrollTop + row.top - bounds.top - (container.clientHeight - row.height) / 2
  const top = Math.max(0, Math.min(target, container.scrollHeight - container.clientHeight))
  if (Math.abs(container.scrollTop - top) < 1) return
  const reducedMotion = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
  if (reducedMotion || !container.scrollTo) container.scrollTop = top
  else container.scrollTo({ top, behavior: 'smooth' })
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

function onScrollKey(event: KeyboardEvent) {
  if (event.target === scrollRef.value && ['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' '].includes(event.key)) onManualScroll()
}

function seekLine(line: LyricsLine) {
  if (!seekSupported.value || line.timestamp_ms == null) return
  resume()
  emit('seek', seekByLine(line))
}

onUnmounted(resume)
</script>

<template>
  <section id="lyrics-panel" :class="[$style.panel, { [$style.expanded]: expanded }]" :aria-label="t('lyricsPanel')">
    <div v-if="loading && expanded" :class="$style['loading-state']" role="status" :aria-label="t('lyricsLoading')">
      <LoaderCircle :class="$style.spinner" :size="32" aria-hidden="true" />
    </div>
    <p v-else-if="loading" role="status">
      {{ t('lyricsLoading') }}
    </p>
    <template v-else-if="errorKey">
      <div v-if="!expanded" :class="$style.error">
        <p role="alert">
          {{ t(errorKey) }}
        </p>
        <UiButton variant="ghost" @click="retry">
          {{ t('lyricsRetry') }}
        </UiButton>
      </div>
    </template>
    <template v-else-if="!text?.lines.length">
      <p v-if="!expanded" role="status">
        {{ t('lyricsEmpty') }}
      </p>
    </template>
    <template v-else>
      <UiButton v-if="format === 'lrc' && autoScrollPaused" variant="ghost" @click="resume">
        {{ t('lyricsResumeScroll') }}
      </UiButton>
      <div ref="scrollRef" :class="[$style.scroll, { [$style.synced]: format === 'lrc' }]" tabindex="0" @wheel.passive="onManualScroll" @touchmove.passive="onManualScroll" @pointerdown="onManualScroll" @keydown="onScrollKey">
        <ul :class="$style.lines">
          <li v-for="(line, index) in lines" :key="index" :class="[$style.line, { [$style.current]: format === 'lrc' && line === currentLine }]" :aria-current="format === 'lrc' && line === currentLine ? 'true' : undefined">
            <UiButton v-if="seekSupported && line.timestamp_ms != null" variant="ghost" :class="$style['seek-button']" @click="seekLine(line)">
              {{ line.text }}
            </UiButton>
            <span v-else :class="$style['line-text']">{{ line.text }}</span>
          </li>
        </ul>
      </div>
      <div v-if="format === 'lrc' && lines.length" :class="$style.timing" role="group" :aria-label="t('lyricsOffset')">
        <span :class="$style['timing-label']">{{ t('lyricsSyncLabel') }}</span>
        <UiButton id="lyrics-timing-later" variant="ghost" :aria-label="t('lyricsTimingLater', { step: timingStepMs })" :title="t('lyricsTimingLater', { step: timingStepMs })" @click="adjustTiming(-1)">
          −{{ timingStepMs }}
        </UiButton>
        <UiButton id="lyrics-timing-reset" variant="ghost" :aria-label="t('lyricsTimingReset', { offset: timingValue })" :title="t('lyricsTimingReset', { offset: timingValue })" @click="resetTiming">
          <span aria-live="polite">{{ timingValue }}</span>
        </UiButton>
        <UiButton id="lyrics-timing-earlier" variant="ghost" :aria-label="t('lyricsTimingEarlier', { step: timingStepMs })" :title="t('lyricsTimingEarlier', { step: timingStepMs })" @click="adjustTiming(1)">
          +{{ timingStepMs }}
        </UiButton>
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

.loading-state {
  display: grid;
  flex: 1;
  min-block-size: 0;
  place-items: center;
  color: var(--color-text-primary);
}

.spinner {
  animation: spin 1s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

.error {
  color: var(--color-error);
}

.timing {
  display: flex;
  flex: none;
  justify-content: center;
  align-items: center;
  gap: var(--space-xs);
}

.timing button {
  padding-inline: var(--space-sm);
  color: var(--color-text-primary);

  @include type.text-style(secondary);
  @include type.text-tabular;
}

.scroll {
  overflow-y: auto;
  flex: 1;
  min-block-size: 0;
  overflow-wrap: anywhere;
}

.synced {
  container-type: size;
  scroll-behavior: auto;
  mask-image: linear-gradient(to bottom, transparent, black 9%, black 91%, transparent);
}

.lines {
  display: flex;
  flex-direction: column;
  gap: var(--space-xs);
  margin: 0;
  padding: 0;
  list-style: none;
}

.synced .lines {
  gap: var(--space-sm);
  padding: 45cqh var(--space-md);
}

.line {
  color: var(--color-text-secondary);
  white-space: pre-wrap;
  overflow-wrap: anywhere;

  @include type.text-style(lyrics);
}

.line-text, .seek-button.seek-button {
  display: block;
  inline-size: 100%;
  padding: var(--space-xs) 0;
  border: 0;
  background: transparent;
  color: inherit;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  block-size: auto;

  @include type.text-inherit;
  @include type.text-align-start;
}

.synced .line {
  opacity: 0.7;

  @include type.text-weight(semibold);

  transition: color 280ms ease, opacity 280ms ease;
}

.synced .line-text, .synced .seek-button {
  transform-origin: left center;
  transform: scale(0.75);
  transition: transform 280ms ease;
}

.synced .current {
  color: var(--color-text-primary);
  opacity: 1;
}

.synced .current .line-text, .synced .current .seek-button {
  transform: scale(1.1);
}

.expanded .line {
  @include type.text-style(lyrics-display);
}

.expanded .line-text, .expanded .seek-button.seek-button {
  @include type.text-align-center;

  transform-origin: center;
}

.expanded .synced .lines {
  gap: var(--space-lg);
  padding-inline: 8%;
}

@media (prefers-reduced-motion: reduce) {
  .spinner {
    animation: none;
  }

  .synced .line, .synced .line-text, .synced .seek-button {
    transition: none;
  }
}

.timing-label {
  display: none;
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .panel:not(.expanded) {
    padding: 0 13px 5px;
  }

  :global(:root[data-ambient-desktop]) .panel:not(.expanded) .synced {
    margin-inline-start: -12px;
    padding-inline-start: 12px;
    mask-image: none;
  }

  :global(:root[data-ambient-desktop]) .panel:not(.expanded) .lines {
    gap: 7px;
  }

  :global(:root[data-ambient-desktop]) .panel:not(.expanded) .synced .lines {
    padding-inline: 4px;
  }

  :global(:root[data-ambient-desktop]) .panel:not(.expanded) .line {
    @include type.text-style(section);
    @include type.text-weight(medium);
  }

  :global(:root[data-ambient-desktop]) .panel:not(.expanded) .line-text,
  :global(:root[data-ambient-desktop]) .panel:not(.expanded) .seek-button {
    min-block-size: 0;
    padding-block: 0;
    transform: none;
  }

  :global(:root[data-ambient-desktop]) .panel:not(.expanded) .synced .current {
    border-inline-start: 4px solid var(--color-accent);
    padding-inline-start: 12px;
    margin-inline-start: -16px;

    @include type.text-style(title);
    @include type.text-weight(extra-bold);
  }

  :global(:root[data-ambient-desktop]) .panel:not(.expanded) .timing {
    justify-content: space-between;
    border-block-start: var(--border-width) solid var(--glass-border);
    padding-block-start: 14px;
    gap: 7px;
  }

  :global(:root[data-ambient-desktop]) .panel:not(.expanded) .timing-label {
    display: block;
    margin-inline-end: auto;
    color: var(--color-text-secondary);

    @include type.text-style(body);
  }

  :global(:root[data-ambient-desktop]) .panel:not(.expanded) .timing button {
    min-block-size: 40px;
    min-inline-size: 60px;
    background: var(--ag-control-fill);
    border-color: var(--glass-border);
  }
}
</style>
