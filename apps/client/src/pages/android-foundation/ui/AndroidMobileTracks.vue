<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDownloadRow, AndroidTrack } from '../../../shared/platform'
import { Ellipsis, Heart } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton } from '../../../shared/ui'
import { readyTrackFormats } from '../model/androidTrackPresentation'
import AndroidMobileCover from './AndroidMobileCover.vue'
const props = defineProps<{ rows: AndroidTrack[], releaseId?: string, busy: boolean, currentRecordingId?: string, downloadRows?: AndroidDownloadRow[], likedIds?: ReadonlySet<string> }>()
defineEmits<{ play: [track: AndroidTrack], actions: [track: AndroidTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const ready = computed(() => readyTrackFormats(props.downloadRows))
function time(ms?: number) {
  if (!ms) return ''
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <div :class="$style.list">
    <article v-for="row in rows" :key="`${row.id}:${row.disc ?? 0}:${row.position ?? 0}`" :class="[$style.row, { [$style.current]: row.id === currentRecordingId }]">
      <button type="button" :class="$style.track" :disabled="busy" @click="$emit('play',row)">
        <span :class="$style.cover"><AndroidMobileCover :id="row.providerId ? undefined : row.id" :release-id="releaseId ?? row.metadata?.release_id" kind="recording" /></span>
        <span :class="$style.text"><strong>{{ row.title }}</strong><span>{{ row.artists?.map(artist => artist.name).join(', ') }}</span></span>
      </button>
      <span v-if="ready.get(row.id)" :class="$style.format">{{ ready.get(row.id) }}</span>
      <span v-else-if="row.duration_ms" :class="$style.duration">{{ time(row.duration_ms) }}</span>
      <Heart v-if="likedIds?.has(row.id)" :class="$style.liked" :size="18" fill="currentColor" aria-hidden="true" />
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
  min-inline-size: 0;
}

.row {
  display: flex;
  align-items: center;
  min-block-size: 58px;
  min-inline-size: 0;
  border: 1px solid transparent;
  border-radius: 12px;
  padding-inline-start: 4px;
}

.current {
  background: var(--color-hover);
  border-color: var(--glass-border);
}

.current strong {
  color: var(--color-accent);
}

.track {
  display: flex;
  align-items: center;
  flex: 1;
  min-inline-size: 0;
  min-block-size: 56px;
  padding: 6px 0;
  background: transparent;
  color: inherit;
  border: 0;

  @include type.text-inherit;
  @include type.text-align-start;
}

.cover {
  flex: 0 0 44px;

  --mobile-cover-radius: 8px;
}

.text {
  display: grid;
  min-inline-size: 0;
  gap: 2px;
  margin-inline-start: 12px;
}

.text strong, .text span {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.text strong {
  @include type.text-style(action);
  @include type.text-weight(bold);
}

.text span, .duration, .format {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.duration, .format, .liked {
  flex: none;
  margin-inline-start: 8px;
}

.format {
  @include type.text-weight(bold);
}

.duration {
  @include type.text-tabular;
}

.liked {
  color: var(--color-accent);
}

.row > button:last-child {
  min-inline-size: 48px;
  min-block-size: 48px;
  border-radius: 50%;
  margin-inline-start: 4px;
}

@media (width <= 345px) {
  .duration {
    display: none;
  }
}
</style>
