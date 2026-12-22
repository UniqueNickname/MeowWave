<script setup lang="ts">
import type { AppLocale, Messages } from '../i18n'
import { Clock3 } from '@lucide/vue'
import { computed, provide } from 'vue'
import { useI18n } from 'vue-i18n'

import { trackListHideAlbum } from './trackListLayout'

const props = defineProps<{ ordered?: boolean; actionsWidth?: string; hideHeader?: boolean; hideAlbum?: boolean; showAdded?: boolean; compact?: boolean; collectionHeading?: string; artistColumn?: boolean }>()
provide(trackListHideAlbum, computed(() => Boolean(props.hideAlbum)))
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div data-track-list :class="[$style.list, { [$style['with-added']]: showAdded, [$style['without-album']]: hideAlbum, [$style.compact]: compact }]" :style="{ '--track-list-actions': actionsWidth }">
    <div v-if="!hideHeader" data-track-list-header :class="$style.header" aria-hidden="true">
      <span v-if="collectionHeading" :class="$style['collection-heading']">{{ collectionHeading }}</span>
      <template v-else>
        <span :class="$style.number">#</span>
        <span>{{ t('trackListTitle') }}</span>
      </template>
      <span v-if="!compact && !hideAlbum" data-track-list-album :class="$style.album">{{ t(artistColumn ? 'catalogArtist' : 'trackListAlbum') }}</span>
      <span v-if="showAdded && !compact" :class="$style.added">{{ t('playlistAddedAt') }}</span>
      <span :class="$style.actions" />
      <span v-if="!compact" data-track-list-duration :class="$style.duration"><Clock3 :size="15" /></span>
      <span v-if="!compact" :class="$style.menu" />
    </div>
    <component :is="ordered ? 'ol' : 'ul'" :class="$style.items">
      <slot />
    </component>
  </div>
</template>

<style module lang="scss">
@use '../styles/typography' as type;
@use 'track-list-layout' as layout;

.list {
  container: track-list / inline-size;
  min-inline-size: 0;

  @include layout.menu-size;
}

/* Reserve the same actions column for every row and its header. */
.list:has(:global([data-track-download-row])) {
  --track-list-actions-min: var(--track-list-download-actions-min);
}

.header {
  display: grid;
  align-items: center;
  gap: var(--space-sm);
  padding: var(--ag-list-header-padding, var(--space-sm));
  min-block-size: var(--ag-list-header-height, 0);
  border-block-end: 1px solid var(--color-panel-border);
  color: var(--color-text-secondary);

  @include layout.columns;
  @include type.text-style(compact);
}

:where(.with-added:not(.without-album)) .header {
  @include layout.columns($added: 6.5rem);
}

:where(.without-album:not(.with-added)) .header {
  @include layout.columns($album: null);
}

:where(.with-added.without-album) .header {
  @include layout.columns($album: null, $added: 6.5rem);
}

.header > :nth-child(2):not(.album) {
  padding-inline-start: var(--ag-list-title-offset, 0);
}

.header + .items {
  margin-block-start: var(--ag-list-after-header-gap, 0);
}

.collection-heading {
  grid-column: 1 / 3;
  color: var(--color-text-primary);

  @include type.text-style(section);
  @include type.text-weight(extra-bold);
}

.number {
  @include type.text-align-center;
}

.duration {
  display: flex;
  justify-content: center;
}

.items {
  padding: 0;
  margin: 0;
  list-style: none;
}

@container track-list (width <= 40rem) {
  .list .header {
    @include layout.narrow-columns;
  }

  .album, .added {
    display: none;
  }
}

@container track-list (width <= 30rem) {
  .list .header {
    grid-template-columns: 2rem minmax(0, 1fr);
  }

  .actions, .duration, .menu {
    display: none;
  }
}

.list.compact .header {
  @include layout.compact-columns;
}
</style>
