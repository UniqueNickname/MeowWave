<script setup lang="ts">
import type { AppLocale, Messages } from '../i18n'
import { LoaderCircle, Music2, Pause, Play } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'

const props = defineProps<{
  title: string
  subtitle?: string
  artwork?: string | null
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
const failed = ref(false)
const isPlaying = computed(() => props.active && props.playing)
const label = computed(() => isPlaying.value ? t('trackPause', { title: props.title }) : props.playLabel)
watch(() => props.artwork, () => { failed.value = false })
</script>

<template>
  <div :class="[$style.row, { [$style.active]: active, [$style.playing]: isPlaying, [$style.compact]: compact }]" :aria-current="active ? 'true' : undefined">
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
      <span :class="$style.artwork">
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
    <span v-if="!compact" :class="$style.album" :title="album"><slot name="album">{{ album || '—' }}</slot></span>
    <span v-if="showAdded && !compact" :class="$style.added">{{ addedAt || '—' }}</span>
    <span v-if="!compact" :class="$style.duration"><slot name="duration">{{ duration || '—' }}</slot></span>
    <div v-if="$slots.actions" :class="$style.actions">
      <slot name="actions" />
    </div>
    <div v-if="$slots.feedback" :class="$style.feedback">
      <slot name="feedback" />
    </div>
  </div>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.row {
  display: grid;
  grid-template-columns: var(--track-list-columns, 2rem minmax(0, 2fr) minmax(0, 1fr) 3.5rem var(--track-list-actions, 8rem));
  align-items: center;
  gap: var(--space-sm);
  min-inline-size: 0;
  min-block-size: 3.5rem;
  padding: var(--space-xs) var(--space-sm);
  border-radius: var(--radius-control);
}

.row:hover, .row:focus-within {
  background: var(--color-hover);
}

.row.active {
  background: var(--color-selected);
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
  gap: var(--space-sm);
  min-inline-size: 0;
}

.artwork {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: 2.5rem;
  block-size: 2.5rem;
  overflow: hidden;
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-muted);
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
  @include type.text-style(secondary);
}

.subtitle, .album, .added, .duration, .feedback {
  color: var(--color-text-secondary);

  @include type.text-style(compact);
}

.duration {
  @include type.text-align-end;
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

.feedback {
  grid-column: 2 / -1;
}

@container track-list (width <= 40rem) {
  .row {
    grid-template-columns: 2rem minmax(0, 1fr) 3rem var(--track-list-actions, 8rem);
  }

  .album, .added {
    display: none;
  }
}

@container track-list (width <= 30rem) {
  .row {
    grid-template-columns: 2rem minmax(0, 1fr) 3rem;
  }

  .actions {
    grid-column: 2 / -1;
  }
}

.row.compact {
  grid-template-columns: 1.5rem minmax(0, 1fr) auto;
  gap: var(--space-xs);
}

.compact .actions {
  grid-column: 3;
  flex-wrap: nowrap;
}

.compact .track {
  gap: var(--space-xs);
}

.compact .artwork {
  inline-size: 2rem;
  block-size: 2rem;
}
</style>
