<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { Code, FileText } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiPanel } from '../../../shared/ui'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const formats = [
  {
    id: 'spotify',
    label: 'Spotify JSON',
    description: 'importFormatSpotify',
    fields: [
      { name: 'trackName', hint: 'importFieldTitleRequired' },
      { name: 'artistName', hint: 'importFieldArtistRecommended' },
      { name: 'albumName', hint: 'importFieldAlbumOptional' },
      { name: 'trackUri', hint: 'importFieldSpotifyUriOptional' },
    ],
    example: JSON.stringify({ tracks: [{ trackUri: 'spotify:track:1n1y2kFPISpF9WGD3JaFo5', trackName: 'Suzume', artistName: 'RADWIMPS', albumName: 'Suzume (Motion Picture Soundtrack)' }] }, null, 2),
  },
  {
    id: 'json',
    label: 'JSON',
    description: 'importFormatJson',
    fields: [
      { name: 'title / name', hint: 'importFieldTitleRequired' },
      { name: 'artists / artist', hint: 'importFieldArtistsOptional' },
      { name: 'release / album', hint: 'importFieldAlbumOptional' },
      { name: 'duration_ms', hint: 'importFieldMilliseconds' },
      { name: 'path', hint: 'importFieldPath' },
      { name: 'provider_ref', hint: 'importFieldSpotifyUriOptional' },
    ],
    example: JSON.stringify([{ title: 'Example song', artists: ['Example artist'], release: 'Example album', duration_ms: 210000 }], null, 2),
  },
  {
    id: 'csv',
    label: 'CSV',
    description: 'importFormatCsv',
    fields: [
      { name: 'title / name', hint: 'importFieldTitleRequired' },
      { name: 'artists / artist / performer', hint: 'importFieldCsvArtists' },
      { name: 'release / album', hint: 'importFieldAlbumOptional' },
      { name: 'duration_ms', hint: 'importFieldMilliseconds' },
      { name: 'path / file / filename', hint: 'importFieldPath' },
    ],
    example: 'title,artists,release,duration_ms\n"Example song","Artist A; Artist B","Example album",210000',
  },
  {
    id: 'm3u8',
    label: 'M3U / M3U8',
    description: 'importFormatM3u',
    fields: [
      { name: '#EXTM3U', hint: 'importFieldM3uHeader' },
      { name: '#EXTINF', hint: 'importFieldM3uInfo' },
      { name: 'path', hint: 'importFieldPath' },
    ],
    example: '#EXTM3U\n#EXTINF:210,Example artist - Example song\nmusic/example.flac',
  },
] as const
const selected = ref<typeof formats[number]['id']>('spotify')
const current = computed(() => formats.find(format => format.id === selected.value) ?? formats[0])
</script>

<template>
  <UiPanel :class="$style.guide" aria-labelledby="import-format-heading">
    <div :class="$style.heading">
      <FileText :size="22" aria-hidden="true" />
      <div>
        <h2 id="import-format-heading">
          {{ t('importFormatsHeading') }}
        </h2>
        <p>{{ t('importFormatsHint') }}</p>
      </div>
    </div>
    <div :class="$style.tabs" role="group" :aria-label="t('importFormatsHeading')">
      <UiButton v-for="format in formats" :key="format.id" :variant="selected === format.id ? 'primary' : 'soft'" :aria-pressed="selected === format.id" @click="selected = format.id">
        {{ format.label }}
      </UiButton>
    </div>
    <p>{{ t(current.description) }}</p>
    <dl :class="$style.fields">
      <div v-for="field in current.fields" :key="field.name">
        <dt><code>{{ field.name }}</code></dt>
        <dd>{{ t(field.hint) }}</dd>
      </div>
    </dl>
    <div :class="$style.example">
      <div :class="$style['example-heading']">
        <Code :size="16" aria-hidden="true" />
        {{ t('importFormatExample') }}
      </div>
      <pre><code>{{ current.example }}</code></pre>
    </div>
    <p :class="$style.note">
      {{ t('importFormatLimits') }}
    </p>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.guide {
  display: grid;
  gap: var(--space-md);
}

.heading {
  display: flex;
  align-items: flex-start;
  gap: var(--space-sm);
}

.heading h2, .guide p {
  margin: 0;
}

.heading p, .note {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.tabs {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.fields {
  display: grid;
  margin: 0;
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
}

.fields > div {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 12rem), 1fr));
  gap: var(--space-xs);
  padding: var(--space-sm);
}

.fields > div + div {
  border-block-start: var(--border-width) solid var(--color-panel-border);
}

.fields dt, .fields dd {
  min-inline-size: 0;
  margin: 0;
  overflow-wrap: anywhere;
}

.fields dt {
  color: var(--color-accent);
}

.fields dd {
  color: var(--color-text-secondary);
}

.example {
  min-inline-size: 0;
  padding: var(--space-md);
  border-radius: var(--radius-control);
  background: var(--color-field);
}

.example-heading {
  display: flex;
  align-items: center;
  gap: var(--space-xs);
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
  @include type.text-weight(semibold);
}

.example pre {
  margin: var(--space-sm) 0 0;
  overflow: auto;
  white-space: pre-wrap;
  overflow-wrap: anywhere;

  @include type.text-style(compact);
}
</style>
