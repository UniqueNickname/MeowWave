<script setup lang="ts">
import type { AppLocale, Messages } from '../i18n'
import { Clock3 } from '@lucide/vue'
import { useI18n } from 'vue-i18n'

defineProps<{ ordered?: boolean; actionsWidth?: string; hideHeader?: boolean; showAdded?: boolean; compact?: boolean }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div :class="[$style.list, { [$style['with-added']]: showAdded, [$style.compact]: compact }]" :style="{ '--track-list-actions': actionsWidth }">
    <div v-if="!hideHeader" :class="$style.header" aria-hidden="true">
      <span :class="$style.number">#</span>
      <span>{{ t('trackListTitle') }}</span>
      <span v-if="!compact" :class="$style.album">{{ t('trackListAlbum') }}</span>
      <span v-if="showAdded && !compact" :class="$style.added">{{ t('playlistAddedAt') }}</span>
      <span v-if="!compact" :class="$style.duration"><Clock3 :size="15" /></span>
      <span :class="$style.actions" />
    </div>
    <component :is="ordered ? 'ol' : 'ul'" :class="$style.items">
      <slot />
    </component>
  </div>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.list {
  container: track-list / inline-size;
  min-inline-size: 0;
}

.header {
  display: grid;
  grid-template-columns: var(--track-list-columns, 2rem minmax(0, 2fr) minmax(0, 1fr) 3.5rem var(--track-list-actions, 8rem));
  align-items: center;
  gap: var(--space-sm);
  padding: var(--space-sm);
  border-block-end: 1px solid var(--color-panel-border);
  color: var(--color-text-secondary);

  @include type.text-style(compact);
}

.with-added {
  --track-list-columns: 2rem minmax(0, 2fr) minmax(0, 1fr) 6.5rem 3.5rem var(--track-list-actions, 8rem);
}

.number {
  @include type.text-align-center;
}

.duration {
  display: flex;
  justify-content: flex-end;
}

.items {
  padding: 0;
  margin: 0;
  list-style: none;
}

@container track-list (width <= 40rem) {
  .header {
    grid-template-columns: 2rem minmax(0, 1fr) 3rem var(--track-list-actions, 8rem);
  }

  .album, .added {
    display: none;
  }
}

@container track-list (width <= 30rem) {
  .header {
    grid-template-columns: 2rem minmax(0, 1fr) 3rem;
  }

  .actions {
    display: none;
  }
}

.compact .header {
  grid-template-columns: 1.5rem minmax(0, 1fr) auto;
}
</style>
