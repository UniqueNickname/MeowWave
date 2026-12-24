<script setup lang="ts">
import type { AppLocale, Messages } from '../i18n'
import { LoaderCircle, Music2, Pause, Play } from '@lucide/vue'
import { computed, inject, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { trackListHideAlbum } from './trackListLayout'

const props = defineProps<{
  title: string
  subtitle?: string
  artistColumn?: boolean
  artwork?: string | null
  artworkLoading?: boolean
  album?: string
  addedAt?: string
  showAdded?: boolean
  duration?: string
  compact?: boolean
  position?: number
  playLabel?: string
  disabled?: boolean
  active?: boolean
  playing?: boolean
  resolving?: boolean
}>()
defineEmits<{ play: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const hideAlbum = inject(trackListHideAlbum, ref(false))
const failed = ref(false)
const isPlaying = computed(() => props.active && props.playing)
const label = computed(() => isPlaying.value ? t('trackPause', { title: props.title }) : props.playLabel)
watch(() => props.artwork, () => { failed.value = false })
</script>

<template>
  <div
    data-track-row :data-track-artist-column="artistColumn || undefined"
    :class="[$style.row, {
      [$style.active]: active, [$style.playing]: isPlaying, [$style.compact]: compact,
      [$style['with-added']]: showAdded, [$style['without-album']]: hideAlbum,
    }]" :aria-current="active ? 'true' : undefined"
  >
    <component
      :is="playLabel ? 'button' : 'span'" :type="playLabel ? 'button' : undefined"
      :disabled="playLabel ? disabled : undefined" :aria-label="label" :title="label"
      :class="$style.position" :aria-busy="resolving || undefined" @click="playLabel && $emit('play')"
    >
      <LoaderCircle v-if="resolving" :class="$style.spinner" :size="16" aria-hidden="true" />
      <template v-else>
        <span :class="$style.number"><slot name="position">{{ position ?? '—' }}</slot></span>
        <Pause v-if="playLabel && isPlaying" :class="$style.control" :size="16" aria-hidden="true" />
        <Play v-else-if="playLabel" :class="$style.control" :size="16" aria-hidden="true" />
      </template>
    </component>
    <div :class="$style.track">
      <span :class="[$style.artwork, { [$style['artwork-loading']]: artworkLoading }]">
        <slot name="artwork">
          <img v-if="artwork && !failed" :src="artwork" alt="" loading="lazy" @error="failed = true">
          <Music2 v-else :size="18" aria-hidden="true" />
        </slot>
      </span>
      <div :class="$style.details">
        <strong :title="title"><slot name="title">{{ title }}</slot></strong>
        <div :class="$style.subtitle" :title="subtitle">
          <slot name="subtitle">
            {{ subtitle }}
          </slot>
        </div>
        <slot name="details" />
      </div>
    </div>
    <span v-if="!compact && !hideAlbum" data-track-row-album :class="$style.album" :title="album"><slot name="album">{{ album || '—' }}</slot></span>
    <span v-if="showAdded && !compact" :class="$style.added">{{ addedAt || '—' }}</span>
    <div v-if="!compact || $slots.actions || $slots.menu" :class="$style.actions">
      <slot name="actions" />
      <slot v-if="compact" name="menu" />
    </div>
    <span v-if="!compact" data-track-row-duration :class="$style.duration"><slot name="duration">{{ duration || '—' }}</slot></span>
    <div v-if="!compact" :class="$style.menu">
      <slot name="menu" />
    </div>
    <div v-if="$slots.feedback" :class="$style.feedback">
      <slot name="feedback" />
    </div>
  </div>
</template>

<style module lang="scss">
@use '../styles/typography' as type;
@use 'track-list-layout' as layout;

.row {
  display: grid;
  align-items: center;
  gap: var(--space-sm);
  min-inline-size: 0;
  min-block-size: 3.625rem;
  padding: var(--space-xs) var(--ag-row-inline-padding, var(--space-sm));
  border-radius: var(--ag-row-radius, var(--radius-control));

  @include layout.menu-size;
  @include layout.columns;
}

.row:where(.with-added:not(.without-album)) {
  @include layout.columns($added: 6.5rem);
}

.row:where(.without-album:not(.with-added)) {
  @include layout.columns($album: null);
}

.row:where(.with-added.without-album) {
  @include layout.columns($album: null, $added: 6.5rem);
}

.row:hover, .row:focus-within {
  background: var(--ag-row-hover, var(--color-hover));
}

// Reserve the action space and keep the controls in the tab order. Reveal the
// whole row on keyboard focus, without hiding pressed or downloading states.
@media (hover: hover) and (pointer: fine) {
  .row:not(:hover, :focus-within) .actions :global([data-track-row-action='like']:not([aria-pressed='true'], [aria-busy='true'])),
  .row:not(:hover, :focus-within) .actions :global([data-track-row-action='download']:not([aria-busy='true'])) {
    opacity: 0;
  }
}

.row.active {
  background: var(--ag-row-active, var(--color-selected));
  box-shadow: inset 0 0 0 1px var(--glass-border);
}

.row.active .details strong {
  color: var(--color-accent);
}

.position {
  display: grid;
  place-items: center;
  inline-size: 100%;
  min-block-size: 2rem;
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--color-text-secondary);

  @include type.text-inherit;
  @include type.text-tabular;
}

button.position {
  cursor: pointer;
}

button.position:disabled {
  cursor: default;
  opacity: 0.6;
}

.spinner {
  color: var(--color-accent);
  animation: track-spinner 1s linear infinite;
}

@keyframes track-spinner {
  to {
    transform: rotate(360deg);
  }
}

@media (prefers-reduced-motion: reduce) {
  .spinner {
    animation: none;
  }
}

.control, .number {
  grid-area: 1 / 1;
}

.control {
  opacity: 0;
  color: var(--color-text-primary);
  fill: currentcolor;
}

:where(.row:hover, .row:focus-within, .row.playing) button.position .control {
  opacity: 1;
}

:where(.row:hover, .row:focus-within, .row.playing) button.position .number {
  opacity: 0;
}

@media (hover: none) {
  button.position .control {
    opacity: 1;
  }

  button.position .number {
    opacity: 0;
  }
}

.track {
  display: flex;
  align-items: center;
  gap: var(--ag-row-art-gap, var(--space-sm));
  min-inline-size: 0;
}

.artwork {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: 2.75rem;
  block-size: 2.75rem;
  overflow: hidden;
  border-radius: calc(var(--radius-artwork) / 2);
  background: var(--color-field);
  color: var(--color-text-muted);
}

.artwork-loading {
  background: transparent;
}

.artwork img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.details {
  display: grid;
  flex: 1;
  min-inline-size: 0;
}

.details strong, .subtitle, .album {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.details strong {
  @include type.text-item-title;
}

.subtitle, .album, .added, .duration, .feedback {
  color: var(--color-text-secondary);

  @include type.text-style(compact);
}

.duration {
  @include type.text-align-center;
  @include type.text-tabular;
}

.actions {
  display: flex;
  justify-content: flex-end;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.row:has(:global([data-track-download-row])) {
  --track-list-actions-min: var(--track-list-download-actions-min);
}

.actions:has(:global([data-track-download-row])) {
  flex-wrap: nowrap;
}

.menu {
  display: flex;
  justify-content: center;
}

.feedback {
  grid-column: 2 / -1;
}

@container track-list (width <= 40rem) {
  .row {
    @include layout.narrow-columns;
  }

  .album, .added {
    display: none;
  }
}

@container track-list (width <= 30rem) {
  .row {
    @include layout.stacked-columns;
  }

  .track {
    grid-column: 2 / -1;
  }

  .actions {
    grid-column: 2;
  }

  .duration, .menu {
    align-self: center;
  }

  .duration {
    display: grid;
    align-items: center;
    min-block-size: var(--track-list-menu-size);
  }
}

@container track-list (width <= 20rem) {
  .row:has(:global([data-track-download-row])) {
    --track-download-row-size: 4rem;
  }
}

.row.compact {
  gap: var(--space-xs);

  @include layout.compact-columns;
}

.compact .actions {
  grid-column: 3;
  flex-wrap: nowrap;
}

.compact .track {
  grid-column: 2;
  gap: var(--ag-queue-gap, var(--space-xs));
}

.compact .artwork {
  inline-size: var(--ag-queue-artwork, 2rem);
  block-size: var(--ag-queue-artwork, 2rem);
}

@container track-list (width > 40rem) {
  .row[data-track-artist-column] .subtitle {
    display: none;
  }
}
</style>
