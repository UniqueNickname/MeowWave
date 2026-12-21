<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LyricsErrorCode, LyricsLine } from '../model/types'
import type { LyricsWorkspace } from '../model/useLyricsWorkspace'
import { LoaderCircle, Settings } from '@lucide/vue'
import { computed, nextTick, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDropdownMenu } from '../../../shared/ui'
import { automaticVariant } from '../model/preferences'
import LyricsAlignment from './LyricsAlignment.vue'
import LyricsEditor from './LyricsEditor.vue'
import LyricsWords from './LyricsWords.vue'

const props = defineProps<{ workspace: LyricsWorkspace; expanded?: boolean }>()
const emit = defineEmits<{ seek: [positionMs: number] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { text, alignment, edit, provider, variants, selectedVariant, preferredUnavailable, chooseVariant, error, loading, retry, autoScrollPaused, activeLineIndex, rows, observeTiming, format, seekSupported, seekByLine, pauseAutoScroll, resumeAutoScroll, timingOffset, timingStepMs, adjustTiming, resetTiming } = props.workspace

const { scope: editScope, eligible: editEligible, error: editError, status: editStatus, saving: editSaving } = edit
const editorMode = ref<'edit' | 'restore'>()
const alignmentOpen = ref(false)
watch(editScope, () => {
  editorMode.value = undefined
  alignmentOpen.value = false
}, { flush: 'sync' })
const syncKeys = {
  plain: 'lyricsVariantPlain',
  line: 'lyricsVariantLine',
  word: 'lyricsVariantWord',
  syllable: 'lyricsVariantSyllable',
} as const

function languageLabel(language?: string | null) {
  if (!language) return t('lyricsVariantUnknownLanguage')
  try {
    return new Intl.DisplayNames([locale.value], { type: 'language' }).of(language) ?? language
  } catch {
    return language
  }
}

const variantOptions = computed(() => {
  const choices = variants.value.map(variant => ({
    value: variant.id,
    label: t('lyricsVariantLabel', {
      source: variant.source === 'local_alignment' ? t('lyricsAlignmentSource') : variant.source === 'lrc_red' ? 'lrc.red' : 'LRCLIB',
      language: languageLabel(variant.language),
      sync: t(syncKeys[variant.sync]),
    }),
  }))
  const seen = new Map<string, number>()
  return [
    { value: automaticVariant, label: t('lyricsVariantAutomatic') },
    ...choices.map((choice) => {
      const index = (seen.get(choice.label) ?? 0) + 1
      seen.set(choice.label, index)
      return choices.filter(option => option.label === choice.label).length > 1
        ? { ...choice, label: t('lyricsVariantNumbered', { label: choice.label, index }) }
        : choice
    }),
  ]
})

const settingsActions = computed(() => [
  ...((variants.value.length > 1 || selectedVariant.value !== automaticVariant)
    ? variantOptions.value.map(option => ({
        id: option.value,
        label: option.label,
        checked: option.value === selectedVariant.value,
      }))
    : []),
  ...(alignment.canOpen.value ? [{ id: 'alignment', label: t('lyricsAlignmentTitle') }] : []),
  ...(preferredUnavailable.value ? [{ id: 'reset-variant', label: t('lyricsVariantReset') }] : []),
  ...(editEligible.value ? [{ id: 'edit', label: t('lyricsEditOpen'), disabled: editSaving.value }] : []),
  ...(editEligible.value && editStatus.value?.locked
    ? [{ id: 'restore', label: t('lyricsEditRollback'), disabled: editSaving.value }]
    : []),
])

function chooseSetting(id: string) {
  if (id === 'alignment') alignmentOpen.value = true
  else if (id === 'edit' || id === 'restore') editorMode.value = id
  else chooseVariant(id === 'reset-variant' ? automaticVariant : id)
}

const errorKeys: Record<LyricsErrorCode, keyof Messages> = {
  LYRICS_UNAVAILABLE: 'lyricsErrorUnavailable',
  LYRICS_FORMAT_UNSUPPORTED: 'lyricsErrorFormatUnsupported',
  LYRICS_CACHE_EXPIRED: 'lyricsErrorCacheExpired',
  LYRICS_LICENSE_DENIED: 'lyricsErrorLicenseDenied',
  LYRICS_PROVIDER_DISABLED: 'lyricsErrorProviderDisabled',
}

const errorKey = computed(() => error.value ? errorKeys[error.value] : null)
const lines = computed(() => text.value?.lines ?? [])
const showSettings = computed(() => !loading.value && !errorKey.value && lines.value.length > 0 && settingsActions.value.length > 0)
const scrollRef = ref<HTMLDivElement>()
const timingValue = computed(() => t('lyricsTimingValue', { value: timingOffset.value > 0 ? `+${timingOffset.value}` : timingOffset.value }))
let resumeTimer: ReturnType<typeof setTimeout> | undefined

watch([scrollRef, activeLineIndex, format, autoScrollPaused], async () => {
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

function seekLine(line: LyricsLine, event: MouseEvent) {
  if (!seekSupported.value || line.timestamp_ms == null) return
  resume()
  const marker = event.target instanceof Element ? event.target.closest<HTMLElement>('[data-lyric-start]')?.dataset.lyricStart : undefined
  emit('seek', seekByLine(line, marker === undefined ? undefined : Number(marker)))
}

const stopTiming = observeTiming()
onUnmounted(() => {
  resume()
  stopTiming()
})
</script>

<template>
  <section id="lyrics-panel" :class="[$style.panel, { [$style.expanded]: expanded }]" :aria-label="t('lyricsPanel')">
    <div v-if="!expanded && ($slots['header-actions'] || showSettings)" :class="$style.header">
      <UiDropdownMenu v-if="showSettings" :label="t('lyricsSettings')" :actions="settingsActions" @select="chooseSetting">
        <template #trigger>
          <Settings :size="17" aria-hidden="true" />
        </template>
      </UiDropdownMenu>
      <slot name="header-actions" />
    </div>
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
      <LyricsAlignment v-if="!expanded && alignmentOpen" :alignment="alignment" @close="alignmentOpen = false" />
      <LyricsEditor v-if="!expanded && editorMode && editEligible" :key="editScope" :edit="edit" :text="text" :mode="editorMode" @close="editorMode = undefined" />
      <p v-if="editError && !editorMode" :class="$style['edit-error']" role="status">
        {{ t(editError === 'conflict' ? 'lyricsEditConflict' : 'lyricsEditUnavailable') }}
      </p>
      <UiButton v-if="format === 'lrc' && autoScrollPaused" variant="ghost" @click="resume">
        {{ t('lyricsResumeScroll') }}
      </UiButton>
      <div ref="scrollRef" :class="[$style.scroll, { [$style.synced]: format === 'lrc' }]" tabindex="0" @wheel.passive="onManualScroll" @touchmove.passive="onManualScroll" @pointerdown.self="onManualScroll" @keydown="onScrollKey">
        <ul :class="$style.lines">
          <li v-for="(line, index) in lines" :key="index" v-memo="[line, seekSupported, rows[index], index === activeLineIndex, format, locale]" :class="[$style.line, { [$style.current]: format === 'lrc' && index === activeLineIndex }]" :aria-current="format === 'lrc' && index === activeLineIndex ? 'true' : undefined">
            <div v-for="(section, sectionIndex) in rows[index]?.sections" :key="sectionIndex" :class="$style.section" role="heading" aria-level="3">
              {{ section }}
            </div>
            <component :is="seekSupported && line.timestamp_ms != null ? UiButton : 'span'" variant="ghost" :class="seekSupported && line.timestamp_ms != null ? $style['seek-button'] : $style['line-text']" @click="seekLine(line, $event)">
              <LyricsWords v-if="rows[index]?.words" :text="line.text" :words="rows[index]?.words" :workspace="workspace" :index="index" />
              <template v-else>
                {{ line.text }}
              </template>
            </component>
            <div v-for="(annotation, annotationIndex) in rows[index]?.annotations" :key="annotationIndex" :class="$style.annotation" :lang="annotation.language ?? undefined">
              <span :class="$style['annotation-label']" :lang="locale">{{ t(annotation.kind === 'translation' ? 'lyricsTranslation' : 'lyricsRomanization') }}</span>
              {{ annotation.text }}
            </div>
          </li>
        </ul>
      </div>
      <a v-if="provider === 'lrc_red'" href="https://lrc.red/" target="_blank" rel="noopener noreferrer" :class="$style.credit">lrc.red</a>
      <div v-if="format === 'lrc' && lines.length" :class="$style.timing" role="group" :aria-label="t('lyricsOffset')">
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

.header {
  display: flex;
  flex: none;
  align-items: center;
  justify-content: flex-end;
  gap: var(--space-xs);
}

.credit {
  align-self: flex-start;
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

.edit-error {
  margin: 0;

  @include type.text-style(secondary);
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

.annotation, .section {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.annotation-label {
  margin-inline-end: var(--space-xs);

  @include type.text-weight(semibold);
}

.section {
  margin-block-end: var(--space-xs);

  @include type.text-weight(semibold);
}

.expanded .annotation, .expanded .section {
  @include type.text-align-center;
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
</style>
