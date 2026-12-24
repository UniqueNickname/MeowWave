<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidSearchItem, AndroidTrack } from '../../../shared/platform'
import { Search } from '@lucide/vue'
import { onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidBrowse } from '../../../shared/platform'
import { UiButton, UiField } from '../../../shared/ui'
import { useMobilePage } from '../model/useMobilePage'
import AndroidMobileCover from './AndroidMobileCover.vue'

const emit = defineEmits<{ artist: [id: string, name: string], release: [id: string, title: string], track: [track: AndroidTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const query = ref('')
let timer: ReturnType<typeof setTimeout> | undefined
function itemId(row: AndroidSearchItem) { return row.kind === 'artist' ? row.artist.id : row.kind === 'release' ? row.release.id : row.recording.id }
function title(row: AndroidSearchItem) { return row.kind === 'artist' ? row.artist.name : row.kind === 'release' ? row.release.title : row.recording.title }
function subtitle(row: AndroidSearchItem) {
  if (row.kind === 'artist') return t('androidMobile.artist')
  return row.kind === 'release' ? row.release.artists.map(artist => artist.name).join(', ') : row.recording.artists.map(artist => artist.name).join(', ')
}
function open(row: AndroidSearchItem) {
  if (row.kind === 'artist') emit('artist', row.artist.id, row.artist.name)
  else if (row.kind === 'release') emit('release', row.release.id, row.release.title)
  else emit('track', row.recording)
}
const { rows, next, busy, error, sentinel, load, reset } = useMobilePage(cursor => androidBrowse.search(query.value.trim(),cursor), row => `${row.kind}:${itemId(row)}`)
watch(query, () => {
  clearTimeout(timer)
  reset()
  if (query.value.trim()) timer = setTimeout(() => { void load(true) }, 300)
})
onUnmounted(() => clearTimeout(timer))
</script>

<template>
  <section :class="$style.search">
    <div :class="$style.field">
      <Search :size="20" /><UiField id="android-mobile-search" v-model="query" :label="t('androidMobile.search')" :placeholder="t('androidMobile.searchHint')" :max-length="200" />
    </div>
    <template v-if="query.trim()">
      <p v-if="error" role="alert">
        {{ t('androidMobile.error') }} <UiButton @click="load(true)">
          {{ t('authRetry') }}
        </UiButton>
      </p>
      <p v-else-if="busy && !rows.length" role="status">
        {{ t('androidMobile.loading') }}
      </p>
      <p v-else-if="!rows.length">
        {{ t('androidMobile.noResults') }}
      </p>
      <button v-for="row in rows" :key="row.kind + itemId(row)" type="button" :class="$style.row" @click="open(row)">
        <span :class="$style.cover"><AndroidMobileCover :id="itemId(row)" :kind="row.kind" /></span>
        <span :class="$style.text"><strong>{{ title(row) }}</strong><span>{{ subtitle(row) }}</span></span>
      </button>
      <div v-if="next !== null" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
    </template>
    <slot v-else />
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.search {
  display: grid;
  gap: var(--space-sm);
}

.field {
  display: flex;
  align-items: end;
  gap: 0;
  padding: 8px 0 4px;
}

.field > svg {
  flex: none;
  margin-block-end: 14px;
  color: var(--color-text-secondary);
}

.field > :last-child {
  flex: 1;
  min-inline-size: 0;
}

.row {
  display: flex;
  align-items: center;
  gap: 0;
  min-block-size: 62px;
  inline-size: 100%;
  padding: 6px 0;
  border: 0;
  color: inherit;
  background: transparent;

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

.text span {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.sentinel {
  block-size: 1px;
}

.field > * + * {
  margin-inline-start: 8px;
}

.row > * + * {
  margin-inline-start: 12px;
}
</style>
