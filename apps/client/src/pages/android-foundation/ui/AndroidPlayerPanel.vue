<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDownloadControl, AndroidDownloadSnapshot } from '../../../shared/platform'
import { Check, Download, Pause, Play, Repeat, Repeat1, Shuffle, SkipBack, SkipForward } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount } from '../../../shared/platform'
import { UiButton, UiIconButton, UiPanel } from '../../../shared/ui'
import { playbackError, useAndroidPlayback } from '../model/useAndroidPlayback'

const props = defineProps<{ recordings: number, likes: number, downloads?: AndroidDownloadSnapshot, download: (command: AndroidDownloadControl) => Promise<void>, downloadBusy: boolean }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { snapshot, error, busy, queue, control } = useAndroidPlayback()
const source = ref<'catalog' | 'liked'>(props.likes > 0 ? 'liked' : 'catalog')
const rows = ref<Array<{ id: string, title: string, artist: string }>>([])
const listBusy = ref(false)
const listError = ref('')
const next = ref<string | number | null>(null)
const downloaded = computed(() => new Set(props.downloads?.items.filter(row => row.state === 'ready').map(row => row.recording_id) ?? []))
const positionPreview = ref<number | null>(null)
const sentinel = ref<HTMLElement>()
let observer: IntersectionObserver | undefined
let listGeneration = 0

const unavailable = computed(() => busy.value || !snapshot.value?.loaded)
const canControl = computed(() => !unavailable.value && !!snapshot.value?.current)
const playerError = computed(() => error.value || (snapshot.value?.error ? playbackError(snapshot.value.error) : ''))
const sourceEmpty = computed(() => source.value === 'liked' ? props.likes === 0 : props.recordings === 0)
function time(milliseconds: number) {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000))
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
function track(value: Record<string, unknown> | null) {
  if (!value || typeof value.id !== 'string' || typeof value.title !== 'string') return []
  const artists = Array.isArray(value.artists) ? value.artists : []
  return [{ id: value.id, title: value.title, artist: artists.map(item => typeof item?.name === 'string' ? item.name : '').filter(Boolean).join(', ') }]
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
function changeSource(value: 'catalog' | 'liked') {
  if (value === source.value) return
  source.value = value
  void load(true)
}
function seek(event: Event) {
  const value = Number((event.target as HTMLInputElement).value)
  positionPreview.value = null
  void control({ action: 'seek', position_ms: value })
}
onMounted(() => {
  observer = new IntersectionObserver((records) => {
    if (records.some(record => record.isIntersecting) && next.value !== null) void load()
  }, { rootMargin: '120px' })
  void load(true)
})
watch(sentinel, (current, previous) => {
  if (previous) observer?.unobserve(previous)
  if (current) observer?.observe(current)
})
onUnmounted(() => { observer?.disconnect(); listGeneration++ })
</script>

<template>
  <UiPanel :class="$style.panel" :aria-busy="busy">
    <h2>{{ t('androidPlayer.title') }}</h2>
    <div v-if="snapshot?.current" :class="$style.now">
      <strong>{{ snapshot.current.title }}</strong>
      <span>{{ snapshot.current.artist }}</span>
    </div>
    <p v-else>
      {{ t('androidPlayer.chooseTrack') }}
    </p>
    <p v-if="snapshot?.buffering" role="status">
      {{ t('androidPlayer.buffering') }}
    </p>
    <p v-if="playerError" :class="$style.error" role="alert">
      {{ t(playerError) }}
    </p>
    <div :class="$style.controls">
      <UiIconButton :label="t('androidPlayer.shuffle')" :pressed="snapshot?.shuffle" :disabled="!canControl" @click="control({ action: 'shuffle', enabled: !snapshot?.shuffle })">
        <Shuffle :size="20" />
      </UiIconButton>
      <UiIconButton :label="t('androidPlayer.previous')" :disabled="!canControl" @click="control({ action: 'previous' })">
        <SkipBack :size="20" />
      </UiIconButton>
      <UiIconButton variant="primary" :label="t(snapshot?.play_when_ready ? 'androidPlayer.pause' : 'androidPlayer.play')" :disabled="!canControl" @click="control({ action: snapshot?.play_when_ready ? 'pause' : 'play' })">
        <Pause v-if="snapshot?.play_when_ready" :size="22" /><Play v-else :size="22" />
      </UiIconButton>
      <UiIconButton :label="t('androidPlayer.next')" :disabled="!canControl" @click="control({ action: 'next' })">
        <SkipForward :size="20" />
      </UiIconButton>
      <UiIconButton :label="t(snapshot?.repeat === 2 ? 'androidPlayer.repeatOne' : 'androidPlayer.repeat')" :pressed="!!snapshot?.repeat" :disabled="!canControl" @click="control({ action: 'repeat', mode: snapshot?.repeat === 0 ? 1 : snapshot?.repeat === 1 ? 2 : 0 })">
        <Repeat1 v-if="snapshot?.repeat === 2" :size="20" /><Repeat v-else :size="20" />
      </UiIconButton>
    </div>
    <div v-if="snapshot?.current" :class="$style.progress">
      <input :value="positionPreview ?? snapshot.position_ms" type="range" min="0" :max="Math.max(snapshot.duration_ms, 1)" :disabled="!canControl || !snapshot.duration_ms" :aria-label="t('androidPlayer.seek')" @input="positionPreview = Number(($event.target as HTMLInputElement).value)" @change="seek">
      <div :class="$style.times">
        <span>{{ time(positionPreview ?? snapshot.position_ms) }}</span><span>{{ time(snapshot.duration_ms) }}</span>
      </div>
    </div>
    <details v-if="snapshot?.size" :class="$style.queue">
      <summary>{{ t('androidPlayer.queueCount', { count: snapshot.size }) }}</summary>
      <button v-for="item in snapshot.items" :key="item.id" type="button" :class="$style.track" :disabled="busy" @click="control({ action: 'select', entry_id: item.id })">
        <strong>{{ item.title }}</strong><span>{{ item.artist }}</span>
      </button>
    </details>
    <div :class="$style.tabs">
      <UiButton :variant="source === 'liked' ? 'primary' : 'soft'" @click="changeSource('liked')">
        {{ t('androidPlayer.liked') }}
      </UiButton>
      <UiButton :variant="source === 'catalog' ? 'primary' : 'soft'" @click="changeSource('catalog')">
        {{ t('androidPlayer.catalog') }}
      </UiButton>
    </div>
    <div :class="$style.tabs">
      <UiButton :disabled="unavailable || sourceEmpty" @click="queue({ source })">
        <Play :size="16" />{{ t('androidPlayer.playAll') }}
      </UiButton>
      <UiButton :disabled="unavailable || sourceEmpty" @click="queue({ source }, true)">
        <Shuffle :size="16" />{{ t('androidPlayer.shuffleAll') }}
      </UiButton>
    </div>
    <p :class="$style.hint">
      {{ t('androidPlayer.storageOnly') }}
    </p>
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
        <strong>{{ row.title }}</strong><span>{{ row.artist }}</span>
      </button>
      <UiIconButton :label="t(downloaded.has(row.id) ? 'androidDownloads.saved' : 'androidDownloads.download')" :disabled="downloadBusy || downloaded.has(row.id)" @click="download({ action: 'enqueue', recording_id: row.id, allow_metered: false })">
        <Check v-if="downloaded.has(row.id)" :size="20" /><Download v-else :size="20" />
      </UiIconButton>
    </div>
    <div v-if="next !== null && !listError" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
    <UiButton v-if="listError" :disabled="listBusy" @click="load(true)">
      {{ t('authRetry') }}
    </UiButton>
  </UiPanel>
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

.panel .hint {
  @include type.text-style(secondary);
}

.now, .progress {
  display: grid;
  gap: var(--space-xs);
  overflow-wrap: anywhere;
}

.now strong {
  @include type.text-style(section);
}

.controls, .tabs {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  align-items: center;
  gap: var(--space-xs);
}

.controls button {
  min-block-size: 48px;
  min-inline-size: 48px;
}

.tabs button {
  flex: 1 1 auto;
  min-block-size: 48px;
}

.progress input {
  inline-size: 100%;
  min-block-size: 48px;
  accent-color: var(--color-accent);
  margin: 0;
}

.times {
  display: flex;
  justify-content: space-between;

  @include type.text-tabular;
}

.queue summary {
  padding-block: var(--space-sm);
  min-block-size: 48px;
  cursor: pointer;
}

.track {
  display: grid;
  gap: var(--space-xs);
  inline-size: 100%;
  min-block-size: 48px;
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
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

.sentinel {
  block-size: 1px;
}

@media (width <= 360px) {
  .controls {
    display: grid;
    grid-template-columns: repeat(6, minmax(0, 1fr));
    justify-items: center;
  }

  .controls button:nth-child(1) {
    grid-row: 2;
    grid-column: 2 / span 2;
  }

  .controls button:nth-child(2) {
    grid-row: 1;
    grid-column: 1 / span 2;
  }

  .controls button:nth-child(3) {
    grid-row: 1;
    grid-column: 3 / span 2;
  }

  .controls button:nth-child(4) {
    grid-row: 1;
    grid-column: 5 / span 2;
  }

  .controls button:nth-child(5) {
    grid-row: 2;
    grid-column: 4 / span 2;
  }
}

.track-row {
  display: grid;
  grid-template-columns: minmax(0,1fr) auto;
  align-items: center;
  gap: var(--space-xs);
}

.track-row > button:last-child {
  min-inline-size: 48px;
  min-block-size: 48px;
}
</style>
