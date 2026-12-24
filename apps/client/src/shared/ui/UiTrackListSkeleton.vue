<script setup lang="ts">
import type { AppLocale, Messages } from '../i18n'
import { useI18n } from 'vue-i18n'
import UiSkeleton from './UiSkeleton.vue'
import UiTrackList from './UiTrackList.vue'
import UiTrackRow from './UiTrackRow.vue'

withDefaults(defineProps<{ rows?: number; hideHeader?: boolean; hideAlbum?: boolean; actions?: number }>(), { rows: 5, actions: 3 })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div role="status" :aria-label="t('loadingContent')" data-track-list-skeleton :class="$style.loading">
    <UiTrackList :hide-header="hideHeader" :hide-album="hideAlbum">
      <li v-for="index in rows" :key="index" aria-hidden="true">
        <UiTrackRow title="" artwork-loading>
          <template #position>
            <UiSkeleton :class="$style.number" />
          </template>
          <template #artwork>
            <UiSkeleton shape="square" fill-artwork />
          </template>
          <template #title>
            <UiSkeleton :class="[$style.line, $style.title]" />
          </template>
          <template #subtitle>
            <UiSkeleton :class="[$style.line, $style.subtitle]" />
          </template>
          <template #album>
            <UiSkeleton :class="[$style.line, $style.album]" />
          </template>
          <template #duration>
            <UiSkeleton :class="[$style.line, $style.duration]" />
          </template>
          <template #actions>
            <span v-for="action in Math.max(0, actions - 1)" :key="action" :class="$style.action"><UiSkeleton shape="circle" /></span>
          </template>
          <template v-if="actions" #menu>
            <span :class="$style.action"><UiSkeleton shape="circle" /></span>
          </template>
        </UiTrackRow>
      </li>
    </UiTrackList>
  </div>
</template>

<style module lang="scss">
.loading {
  pointer-events: none;
}

.line {
  display: inline-block;
  block-size: 0.65em;
  vertical-align: middle;
}

.number {
  inline-size: 0.5rem;
  block-size: 0.65rem;
}

.title {
  inline-size: min(65%, 11rem);
}

.subtitle {
  inline-size: min(48%, 8rem);
}

.album {
  inline-size: min(68%, 8rem);
}

.duration {
  inline-size: 1.5rem;
}

.action {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: var(--control-size-compact, 2.25rem);
  block-size: var(--control-size-compact, 2.25rem);
}

.action > * {
  inline-size: 0.9rem;
}

@media (pointer: coarse) {
  .action {
    inline-size: var(--control-size);
    block-size: var(--control-size);
  }
}
</style>
