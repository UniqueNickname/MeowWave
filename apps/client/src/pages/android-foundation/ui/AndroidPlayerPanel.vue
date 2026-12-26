<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDownloadControl, AndroidDownloadSnapshot, AndroidPlaybackSource, AndroidTrack } from '../../../shared/platform'
import { Check, Download, Ellipsis, Heart, Play, Shuffle } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount } from '../../../shared/platform'
import { UiButton, UiIconButton } from '../../../shared/ui'

import AndroidMobileCover from './AndroidMobileCover.vue'

const props = defineProps<{ recordings: number, likes: number, downloads?: AndroidDownloadSnapshot, download: (command: AndroidDownloadControl) => Promise<void>, downloadBusy: boolean, source: 'catalog' | 'liked', playerReady: boolean, queue: (source: AndroidPlaybackSource, shuffle?: boolean, start?: string) => Promise<void> }>()
defineEmits<{ actions: [track: AndroidTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const source = computed(() => props.source)
const rows = ref<Array<{ id: string, title: string, artist: string, track: AndroidTrack }>>([])
const listBusy = ref(false)
const listError = ref('')
const next = ref<string | number | null>(null)
const downloaded = computed(() => new Set(props.downloads?.items.filter(row => row.state === 'ready').map(row => row.recording_id) ?? []))
const sentinel = ref<HTMLElement>()
let observer: IntersectionObserver | undefined
let listGeneration = 0

const unavailable = computed(() => !props.playerReady)
const sourceEmpty = computed(() => source.value === 'liked' ? props.likes === 0 : props.recordings === 0)
function track(value: Record<string, unknown> | null) {
  if (!value || typeof value.id !== 'string' || typeof value.title !== 'string') return []
  const artists = Array.isArray(value.artists) ? value.artists : []
  return [{ id: value.id, title: value.title, artist: artists.map(item => typeof item?.name === 'string' ? item.name : '').filter(Boolean).join(', '), track: { id: value.id, title: value.title, artists: artists.filter(item => typeof item?.id === 'string' && typeof item?.name === 'string'), duration_ms: typeof value.duration_ms === 'number' ? value.duration_ms : undefined, metadata: typeof value.metadata === 'object' && value.metadata ? value.metadata as AndroidTrack['metadata'] : undefined } }]
}
async function load(reset = false) {
  if (listBusy.value && !reset) return
  const generation = ++listGeneration
  const previousCursor = reset ? null : next.value
  listBusy.value = true
  listError.value = ''
  if (reset) {
    rows.value = []
    next.value = null
  }
  try {
    if (source.value === 'liked') {
      const page = await androidAccount.collectionPage('like', reset ? 0 : Number(next.value ?? 0), 20)
      if (generation !== listGeneration) return
      const known = new Set(rows.value.map(row => row.id))
      rows.value.push(...page.items.flatMap(item => track(item.metadata)).filter(row => {
        if (known.has(row.id)) return false
        known.add(row.id)
        return true
      }))
      next.value = page.next_offset === previousCursor ? null : page.next_offset
    }
    else {
      const page = await androidAccount.catalogPage('recording', reset ? null : next.value as string | null, 20)
      if (generation !== listGeneration) return
      const known = new Set(rows.value.map(row => row.id))
      rows.value.push(...page.items.flatMap(track).filter(row => {
        if (known.has(row.id)) return false
        known.add(row.id)
        return true
      }))
      next.value = page.next_key === previousCursor ? null : page.next_key
    }
  } catch {
    if (generation === listGeneration) listError.value = 'androidPlayer.listFailed'
  } finally {
    if (generation === listGeneration) listBusy.value = false
  }
}
onMounted(() => {
  observer = new IntersectionObserver((records) => {
    if (records.some(record => record.isIntersecting) && next.value !== null) void load()
  }, { rootMargin: '120px' })
  void load(true)
})
watch([source, () => props.likes, () => props.recordings], () => { void load(true) })
watch(sentinel, (current, previous) => {
  if (previous) observer?.unobserve(previous)
  if (current) observer?.observe(current)
})
onUnmounted(() => { observer?.disconnect(); listGeneration++ })
</script>

<template>
  <section :class="$style.panel" :aria-busy="listBusy">
    <div :class="[$style.hero, {[$style.catalog]:source === 'catalog'}]">
      <span v-if="source === 'liked'" :class="$style.favorite"><Heart :size="48" fill="currentColor" /></span>
      <div :class="$style.heading">
        <h2>{{ t(source === 'liked' ? 'androidPlayer.liked' : 'androidPlayer.catalog') }}</h2>
        <span>{{ t('androidPersonal.trackCount', { count: source === 'liked' ? likes : recordings }) }}</span>
      </div>
      <div :class="$style.actions">
        <UiButton variant="primary" :disabled="unavailable || sourceEmpty" @click="queue({ source })">
          <Play :size="18" fill="currentColor" />{{ t('androidPlayer.playAll') }}
        </UiButton>
        <UiIconButton :label="t('androidPlayer.shuffleAll')" :disabled="unavailable || sourceEmpty" @click="queue({ source }, true)">
          <Shuffle :size="22" />
        </UiIconButton>
      </div>
    </div>
    <div :class="$style.tracks">
      <h3>{{ t('androidMobile.tracks') }}</h3>
      <p v-if="listError" role="alert" :class="$style.error">
        {{ t(listError) }}
      </p>
      <p v-if="listBusy && !rows.length" role="status">
        {{ t('runtimeLoading') }}
      </p>
      <p v-else-if="!rows.length">
        {{ t('androidPlayer.empty') }}
      </p>
      <div v-for="row in rows" :key="row.id" :class="$style['track-row']">
        <button type="button" :class="$style.track" :disabled="unavailable" @click="queue({ source }, false, row.id)">
          <span :class="$style.cover"><AndroidMobileCover :id="row.id" kind="recording" /></span>
          <span :class="$style.text"><strong>{{ row.title }}</strong><span>{{ row.artist }}</span></span>
        </button>
        <UiIconButton :label="t(downloaded.has(row.id) ? 'androidDownloads.saved' : 'androidDownloads.download')" :disabled="downloadBusy || downloaded.has(row.id)" @click="download({ action: 'enqueue', recording_id: row.id, allow_metered: false })">
          <Check v-if="downloaded.has(row.id)" :size="20" /><Download v-else :size="20" />
        </UiIconButton>
        <UiIconButton :label="t('androidMobile.moreActions')" @click="$emit('actions',row.track)">
          <Ellipsis :size="20" />
        </UiIconButton>
      </div>
      <p v-if="listBusy && rows.length" role="status">
        {{ t('runtimeLoading') }}
      </p>
      <div v-if="next !== null && !listError" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
      <UiButton v-if="listError" :disabled="listBusy" @click="load(true)">
        {{ t('authRetry') }}
      </UiButton>
    </div>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: grid;
  gap: 14px;
  margin-block-end: 14px;
}

.panel h2, .panel h3, .panel p {
  margin: 0;
  overflow-wrap: anywhere;
}

.panel h2 {
  @include type.text-heading(title);
}

.panel h3 {
  @include type.text-heading(section);
}

.panel p, .heading span, .text span {
  color: var(--color-text-secondary);
}

.panel .error {
  color: var(--color-negative);
}

.hero, .tracks {
  border: 1px solid var(--glass-border);
  border-radius: 28px;
  background: var(--ag-mobile-panel-fill, var(--fill-panel));
}

.hero {
  display: grid;
  grid-template-columns: minmax(0, 132px) minmax(0, 1fr);
  gap: 14px;
  padding: 14px;
}

.catalog {
  grid-template-columns: minmax(0,1fr);
}

.favorite {
  display: grid;
  place-items: center;
  inline-size: 132px;
  block-size: 132px;
  border-radius: 16px;
  background: var(--fill-favorite);
  color: var(--color-text-primary);
}

.heading {
  display: grid;
  align-content: center;
  gap: 4px;
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.heading span {
  @include type.text-style(secondary);
}

.actions {
  grid-column: 1 / -1;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
}

.actions > * + * {
  margin-inline-start: 16px;
}

.actions button {
  min-block-size: 48px;
}

.actions button:last-child {
  min-inline-size: 48px;
  border-radius: var(--radius-pill);
  background: var(--ag-mobile-control-fill, var(--color-field));
  border-color: var(--glass-border);
  color: var(--color-text-primary);
}

.tracks {
  display: grid;
  gap: 0;
  padding: 14px 6px;
}

.tracks h3, .tracks p {
  margin-inline: 8px;
  margin-block-end: 6px;
}

.track {
  display: flex;
  align-items: center;
  min-inline-size: 0;
  inline-size: 100%;
  min-block-size: 58px;
  padding: 6px;
  border: 0;
  border-radius: 14px;
  background: transparent;
  color: var(--color-text-primary);

  @include type.text-inherit;
  @include type.text-align-start;
}

.track:focus-visible {
  outline: 2px solid var(--color-focus);
  outline-offset: -2px;
}

.track:disabled {
  opacity: 0.6;
}

.cover {
  display: block;
  flex: none;
  inline-size: 44px;
  block-size: 44px;
  border-radius: 10px;
  overflow: hidden;
  background: var(--color-field);
}

.cover > span {
  border-radius: inherit;
}

.text {
  display: grid;
  min-inline-size: 0;
  margin-inline-start: 12px;
}

.text span {
  @include type.text-style(secondary);
}

.text strong {
  @include type.text-style(body);
  @include type.text-weight(bold);
}

.text strong, .text span {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.sentinel {
  block-size: 1px;
}

.track-row {
  display: grid;
  grid-template-columns: minmax(0,1fr) auto auto;
  align-items: center;
  min-block-size: 58px;
}

.track-row > button:not(:first-child) {
  min-inline-size: 48px;
  min-block-size: 48px;
}

@media (width <= 360px) {
  .hero:not(.catalog) {
    grid-template-columns: 104px minmax(0,1fr);
  }

  .favorite {
    inline-size: 104px;
    block-size: 104px;
  }
}
</style>
