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
    <div :class="$style.hero">
      <span v-if="source === 'liked'" :class="$style.favorite"><Heart :size="48" fill="currentColor" /></span>
      <div :class="$style.heading">
        <span>{{ t('androidMobile.library') }}</span><h2>{{ t(source === 'liked' ? 'androidPlayer.liked' : 'androidPlayer.catalog') }}</h2><span>{{ source === 'liked' ? likes : recordings }}</span>
      </div>
      <div :class="$style.tabs">
        <UiButton variant="primary" :disabled="unavailable || sourceEmpty" @click="queue({ source })">
          <Play :size="16" />{{ t('androidPlayer.playAll') }}
        </UiButton>
        <UiIconButton :label="t('androidPlayer.shuffleAll')" :disabled="unavailable || sourceEmpty" @click="queue({ source }, true)">
          <Shuffle :size="22" />
        </UiIconButton>
      </div>
    </div>
    <p v-if="listError" role="alert" :class="$style.error">
      {{ t(listError) }}
    </p>
    <p v-if="listBusy" role="status">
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
        <Ellipsis />
      </UiIconButton>
    </div>
    <div v-if="next !== null && !listError" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
    <UiButton v-if="listError" :disabled="listBusy" @click="load(true)">
      {{ t('authRetry') }}
    </UiButton>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: grid;
  gap: var(--space-md);
  margin-block-end: var(--space-md);
}

.panel h2, .panel p {
  margin: 0;
  overflow-wrap: anywhere;
}

.panel h2 {
  @include type.text-heading(section);
}

.panel p, .panel span {
  color: var(--color-text-secondary);
}

.panel .error {
  color: var(--color-negative);
}

.hero {
  display: grid;
  grid-template-columns: minmax(0,132px) minmax(0,1fr);
  gap: 14px;
  padding: 14px;
  border: 1px solid var(--glass-border);
  border-radius: 24px;
  background: var(--fill-panel);
}

.favorite {
  display: grid;
  place-items: center;
  aspect-ratio: 1;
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

.tabs {
  grid-column: 1 / -1;
}

.tabs {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.tabs button {
  flex: 1 1 auto;
  min-block-size: 48px;
}

.track {
  display: grid;
  grid-template-columns: 48px minmax(0, 1fr);
  align-items: center;
  gap: var(--space-sm);
  inline-size: 100%;
  min-block-size: 48px;
  padding: var(--space-sm);
  border: 0;
  border-radius: var(--radius-control);
  background: transparent;
  color: var(--color-text-primary);
  overflow-wrap: anywhere;

  @include type.text-align-start;
}

.track:focus-visible {
  outline: var(--border-width) solid var(--color-accent);
}

.track:disabled {
  opacity: 0.6;
}

.track span {
  @include type.text-style(secondary);
}

.cover {
  display: grid;
  place-items: center;
  inline-size: 48px;
  block-size: 48px;
  border-radius: var(--space-sm);
  background: var(--color-field);
}

.text {
  display: grid;
  min-inline-size: 0;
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
  gap: var(--space-xs);
}

.track-row > button:last-child {
  min-inline-size: 48px;
  min-block-size: 48px;
}
</style>
