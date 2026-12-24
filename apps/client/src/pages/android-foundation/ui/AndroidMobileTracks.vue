<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidTrack } from '../../../shared/platform'
import { Ellipsis } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton } from '../../../shared/ui'
import AndroidMobileCover from './AndroidMobileCover.vue'
defineProps<{ rows: AndroidTrack[], busy: boolean }>()
defineEmits<{ play: [track: AndroidTrack], actions: [track: AndroidTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
function time(ms?: number) {
  if (!ms) return ''
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <div :class="$style.list">
    <article v-for="row in rows" :key="`${row.id}:${row.disc ?? 0}:${row.position ?? 0}`" :class="$style.row">
      <button type="button" :class="$style.track" :disabled="busy" @click="$emit('play',row)">
        <span :class="$style.cover"><AndroidMobileCover :id="row.id" kind="recording" /></span>
        <span :class="$style.text"><strong>{{ row.title }}</strong><span>{{ row.artists?.map(artist => artist.name).join(', ') }}</span></span>
      </button>
      <span :class="$style.duration">{{ time(row.duration_ms) }}</span>
      <UiIconButton :label="t('androidMobile.moreActions')" @click="$emit('actions',row)">
        <Ellipsis />
      </UiIconButton>
    </article>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.list {
  display: grid;
}

.row {
  display: flex;
  align-items: center;
  gap: 0;
  min-block-size: 62px;
}

.track {
  display: flex;
  align-items: center;
  gap: 0;
  flex: 1;
  min-inline-size: 0;
  min-block-size: 62px;
  padding: 6px 0;
  background: transparent;
  color: inherit;
  border: 0;

  @include type.text-inherit; @include type.text-align-start;
}

.cover {
  flex: 0 0 48px;
}

.text {
  display: grid;
  min-inline-size: 0;
  gap: 2px;
}

.text strong, .text span {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.text span, .duration {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.duration {
  flex: none;

  @include type.text-tabular;
}

.row > button:last-child {
  min-inline-size: 48px;
  min-block-size: 48px;
}

.row > * + * {
  margin-inline-start: 4px;
}

.track > * + * {
  margin-inline-start: 12px;
}
</style>
