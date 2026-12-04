<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogEntry } from '../../../shared/platform'
import { Music2, UserRound } from '@lucide/vue'
import { useI18n } from 'vue-i18n'

defineProps<{ entry: CatalogEntry }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const versions: Record<string, keyof Messages> = {
  live: 'catalogVersionLive',
  remix: 'catalogVersionRemix',
  acoustic: 'catalogVersionAcoustic',
}

function duration(milliseconds: number) {
  const seconds = Math.floor(milliseconds / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <div :class="$style['catalog-row']">
    <span :class="$style.artwork" aria-hidden="true">
      <Music2 v-if="entry.kind === 'recording'" :size="18" />
      <UserRound v-else :size="18" />
    </span>
    <div v-if="entry.kind === 'recording'" :class="$style.details">
      <strong>
        {{ entry.recording.title }}
        <span v-if="Object.hasOwn(versions, entry.recording.version_kind)" :class="$style.version">
          {{ t(versions[entry.recording.version_kind]!) }}
        </span>
      </strong>
      <span>{{ entry.recording.artists.map((artist) => artist.name).join(', ') }}</span>
    </div>
    <div v-else :class="$style.details">
      <strong>{{ entry.artist.name }}</strong>
      <span>{{ t('catalogArtist') }}</span>
    </div>
    <span v-if="entry.kind === 'recording' && entry.recording.duration_ms !== undefined" :class="$style.duration">
      {{ duration(entry.recording.duration_ms) }}
    </span>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.catalog-row {
  display: flex;
  align-items: center;
  gap: var(--space-md);
  padding: var(--space-sm);
}

.artwork {
  flex: none;
  display: grid;
  place-items: center;
  inline-size: 2.5rem;
  block-size: 2.5rem;
  border-radius: var(--radius-control);
  color: var(--color-accent);
  background: var(--color-selected);
}

.details {
  flex: 1;
  display: grid;
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.details span, .duration {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.details .version {
  margin-inline-start: var(--space-xs);
  font-weight: 400;
}

.duration {
  font-variant-numeric: tabular-nums;
}
</style>
