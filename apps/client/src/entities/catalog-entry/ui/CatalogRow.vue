<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogEntry } from '../../../shared/platform'
import { Disc3, Music2, UserRound } from '@lucide/vue'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readCatalogArtwork } from '../../../shared/platform/catalog'

const props = defineProps<{ entry: CatalogEntry; navigable?: boolean }>()
const emit = defineEmits<{ openArtist: [artist: { id: string; name: string }] }>()
const artwork = ref<string | null>(null)
watch(() => props.entry, (entry, _, onCleanup) => {
  artwork.value = null
  if (entry.kind === 'artist') return
  let active = true
  onCleanup(() => { active = false })
  const id = entry.kind === 'release' ? entry.release.id : entry.recording.id
  void readCatalogArtwork(entry.kind, id).then((value) => {
    if (active) artwork.value = value
  }).catch(() => { /* retain the existing icon fallback */ })
}, { immediate: true })
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const versions: Record<string, keyof Messages> = {
  live: 'catalogVersionLive',
  remix: 'catalogVersionRemix',
  acoustic: 'catalogVersionAcoustic',
}
const reportState = {
  available: 'deviceFileAvailable',
  missing: 'deviceFileMissing',
  removed: 'deviceFileRemoved',
} as const

function reportDate(value: string) {
  const date = new Date(value)
  return Number.isNaN(date.getTime()) ? t('deviceReportTimeUnknown')
    : date.toLocaleString(locale.value, { dateStyle: 'medium', timeStyle: 'short' })
}

function duration(milliseconds: number) {
  const seconds = Math.floor(milliseconds / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <div :class="$style['catalog-row']">
    <span :class="$style.artwork" aria-hidden="true">
      <img v-if="artwork" :src="artwork" alt="" :class="$style.cover" @error="artwork = null">
      <Music2 v-else-if="entry.kind === 'recording'" :size="18" />
      <Disc3 v-else-if="entry.kind === 'release'" :size="18" />
      <UserRound v-else :size="18" />
    </span>
    <div v-if="entry.kind === 'recording'" :class="$style.details">
      <strong>
        <span v-if="entry.recording.disc && entry.recording.position" :class="$style.duration">{{ entry.recording.disc }}.{{ entry.recording.track_number ?? entry.recording.position }} · </span>{{ entry.recording.title }}
        <span v-if="Object.hasOwn(versions, entry.recording.version_kind)" :class="$style.version">
          {{ t(versions[entry.recording.version_kind]!) }}
        </span>
      </strong>
      <span v-if="navigable" :class="$style.artists">
        <button v-for="artist in entry.recording.artists" :key="artist.id" type="button" @click="emit('openArtist', artist)">
          {{ artist.name }}
        </button>
      </span>
      <span v-else>{{ entry.recording.artists.map((artist) => artist.name).join(', ') }}</span>
      <details v-if="entry.device_reports?.length" :class="$style.reports">
        <summary>{{ t('deviceFileReports') }}</summary>
        <dl>
          <div v-for="report in entry.device_reports" :key="report.device_id">
            <dt>{{ report.device_id }}</dt>
            <dd>
              <span>{{ t(reportState[report.state]) }}</span>
              <time :datetime="report.updated_at">{{ reportDate(report.updated_at) }}</time>
            </dd>
          </div>
        </dl>
      </details>
    </div>
    <div v-else-if="entry.kind === 'release'" :class="$style.details">
      <strong>{{ entry.release.title }}</strong>
      <span v-if="navigable" :class="$style.artists">
        <button v-for="artist in entry.release.artists" :key="artist.id" type="button" @click="emit('openArtist', artist)">{{ artist.name }}</button>
      </span>
      <span v-else>{{ entry.release.artists.map(artist => artist.name).join(', ') }}</span>
      <span>{{ entry.release.release_date ? `${entry.release.release_date} · ` : '' }}{{ t('catalogRelease') }}</span>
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

.cover {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
  border-radius: inherit;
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

.artists {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.artists button {
  padding: 0;
  border: 0;
  color: inherit;
  font: inherit;
  text-decoration: underline;
  background: transparent;
  cursor: pointer;
}

.duration {
  font-variant-numeric: tabular-nums;
}

.reports {
  @include type.text-style(secondary);

  margin-block-start: var(--space-xs);
  color: var(--color-text-secondary);
}

.reports summary {
  cursor: pointer;
}

.reports dl {
  display: grid;
  gap: var(--space-xs);
  margin-block: var(--space-xs) 0;
}

.reports dd {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs) var(--space-sm);
  margin: 0;
}
</style>
