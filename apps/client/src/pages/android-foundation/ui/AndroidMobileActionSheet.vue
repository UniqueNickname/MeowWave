<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { X } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton, UiModal } from '../../../shared/ui'
import AndroidMobileCover from './AndroidMobileCover.vue'

defineProps<{ title: string, subtitle?: string, kind: 'artist' | 'release' | 'recording' | 'playlist', id?: string, recordingId?: string }>()
defineEmits<{ close: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <UiModal size="sheet" flush :class="$style.modal" :aria-label="title" @close="$emit('close')">
    <div :class="$style.sheet">
      <span :class="$style.handle" aria-hidden="true" />
      <header :class="$style.header">
        <span :class="$style.cover"><AndroidMobileCover :id="id" :kind="kind" :recording-id="recordingId" /></span>
        <span :class="$style.text"><strong>{{ title }}</strong><span v-if="subtitle">{{ subtitle }}</span></span>
        <UiIconButton :label="t('devicePairCancel')" @click="$emit('close')">
          <X :size="22" />
        </UiIconButton>
      </header>
      <div :class="$style.content">
        <slot />
      </div>
    </div>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.modal[open] {
  border-radius: 24px;
  border-color: var(--glass-border);
  background: var(--ag-mobile-sheet-fill, linear-gradient(180deg, var(--color-elevated), var(--color-surface) 75%));
}

.modal::backdrop {
  background: var(--ag-mobile-sheet-scrim, var(--workspace-surface));
}

.sheet {
  display: grid;
  padding: 9px 16px 30px;
}

.handle {
  justify-self: center;
  inline-size: 44px;
  block-size: 4px;
  border-radius: 8px;
  background: var(--color-text-muted);
  opacity: 0.75;
  margin-block-end: 8px;
}

.header {
  display: flex;
  align-items: center;
  min-block-size: 64px;
  padding-block: 4px 8px;
  border-block-end: 1px solid var(--glass-border);
}

.header > * + * {
  margin-inline-start: 14px;
}

.header > button {
  min-inline-size: 48px;
  min-block-size: 48px;
  margin-inline-end: -8px;
}

.cover {
  flex: 0 0 44px;
  align-self: center;
  border-radius: 10px;
  overflow: hidden;
}

.text {
  display: grid;
  flex: 1 1 0;
  min-inline-size: 0;
  gap: 0;
}

.text strong {
  @include type.text-style(track-title);
  @include type.text-weight(bold);
}

.text span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.text strong, .text span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.content {
  display: grid;
  padding-block-start: 4px;
}

.content :global([data-mobile-sheet-group]) + :global([data-mobile-sheet-group]) {
  border-block-start: 1px solid var(--glass-border);
}

.content :global([data-mobile-sheet-action]) {
  display: flex;
  align-items: center;
  inline-size: 100%;
  min-block-size: 48px;
  padding: 6px;
  border: 0;
  border-radius: 8px;
  background: transparent;
  color: inherit;
  overflow-wrap: anywhere;

  @include type.text-style(action);
  @include type.text-weight(bold);
  @include type.text-align-start;
}

.content :global([data-mobile-sheet-action]) > svg {
  flex: none;
  margin-inline-end: 16px;
}

.content :global([data-mobile-sheet-action]):hover:enabled {
  background: var(--color-hover);
}

.content :global([data-mobile-sheet-action]):disabled {
  opacity: 0.6;
}

.content :global([data-mobile-sheet-action][data-danger]) {
  color: var(--color-negative);
}

@media (height <= 680px) {
  .sheet {
    padding-block-end: 16px;
  }
}
</style>
