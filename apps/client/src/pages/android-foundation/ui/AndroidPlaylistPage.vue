<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDownloadControl, AndroidPlaybackSource } from '../../../shared/platform'
import { Download, ListMusic, Music2, Play, Shuffle, Trash2 } from '@lucide/vue'
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount } from '../../../shared/platform'
import { UiButton, UiIconButton } from '../../../shared/ui'
const props = defineProps<{ id: string, busy: boolean, queue: (source: AndroidPlaybackSource, shuffle?: boolean, start?: string) => Promise<void>, download: (command: AndroidDownloadControl) => Promise<void> }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
interface Track { itemId: string, recording: string, title: string, artist: string }
const tracks = ref<Track[]>([])
const title = ref('')
const count = ref(0)
const next = ref<number | null>(null)
const loading = ref(false)
const failed = ref(false)
const sentinel = ref<HTMLElement>()
let observer: IntersectionObserver | undefined
let generation = 0
async function load(reset = false) {
  if (!reset && (loading.value || next.value === null)) return
  const token = ++generation
  loading.value = true
  failed.value = false
  try {
    const page = await androidAccount.playlistRead(props.id, reset ? 0 : next.value ?? 0, 20)
    if (!page.playlist) throw new Error('not found')
    const rows = await Promise.all(page.items.map(async item => {
      const recording = String(item.recording_id)
      const result = await androidAccount.recording(recording)
      const meta = result.recording
      return { itemId: String(item.id), recording, title: typeof meta?.title === 'string' ? meta.title : t('androidMobile.unknown'), artist: Array.isArray(meta?.artists) ? meta.artists.map(artist => artist.name).filter(Boolean).join(', ') : '' }
    }))
    if (token !== generation) return
    const known = new Set(reset ? [] : tracks.value.map(row => row.itemId))
    tracks.value = [...(reset ? [] : tracks.value), ...rows.filter(row => !known.has(row.itemId))]
    title.value = String(page.playlist.title ?? '')
    count.value = Number(page.playlist.item_count) || 0
    next.value = !reset && page.next_offset === next.value ? null : page.next_offset
  } catch { if (token === generation) failed.value = true }
  finally { if (token === generation) loading.value = false }
}
async function remove(itemId: string) {
  try {
    const result = await androidAccount.playlistMutate(props.id, { action: 'remove', item_id: itemId })
    if (result.conflict) throw new Error('conflict')
    await load(true)
  } catch { failed.value = true }
}
onMounted(() => {
  observer = new IntersectionObserver(records => { if (records.some(row => row.isIntersecting)) void load() }, { rootMargin: '120px' })
  void load(true)
})
watch(sentinel, (current, previous) => {
  if (previous) observer?.unobserve(previous)
  if (current) observer?.observe(current)
})
onUnmounted(() => { observer?.disconnect(); generation++ })
</script>

<template>
  <section :class="$style.page">
    <div :class="$style.hero">
      <span :class="$style.artwork"><ListMusic :size="48" /></span>
      <div :class="$style.heading">
        <span>{{ t('androidMobile.playlist') }}</span><h2>{{ title }}</h2><span>{{ count }}</span>
      </div>
      <div :class="$style.actions">
        <UiButton variant="primary" :disabled="busy || !count" @click="queue({source:'playlist',playlist_id:id})">
          <Play :size="18" />{{ t('androidPlayer.playAll') }}
        </UiButton>
        <UiIconButton :label="t('androidPlayer.shuffleAll')" :disabled="busy || !count" @click="queue({source:'playlist',playlist_id:id},true)">
          <Shuffle />
        </UiIconButton>
        <UiIconButton :label="t('androidMobile.downloadPlaylist')" :disabled="busy || !count" @click="download({action:'enqueue_playlist',playlist_id:id,allow_metered:false})">
          <Download />
        </UiIconButton>
      </div>
    </div>
    <p v-if="failed" role="alert">
      {{ t('androidMobile.error') }} <UiButton @click="load(true)">
        {{ t('authRetry') }}
      </UiButton>
    </p>
    <p v-else-if="loading && !tracks.length" role="status">
      {{ t('androidMobile.loading') }}
    </p>
    <p v-else-if="!tracks.length">
      {{ t('androidMobile.noTracks') }}
    </p>
    <div v-for="row in tracks" :key="row.itemId" :class="$style.row">
      <button type="button" :class="$style.track" :disabled="busy" @click="queue({source:'playlist',playlist_id:id},false,row.recording)">
        <span :class="$style.icon"><Music2 :size="20" /></span><span :class="$style.text"><strong>{{ row.title }}</strong><span>{{ row.artist }}</span></span>
      </button>
      <UiIconButton :label="t('androidDownloads.download')" :disabled="busy" @click="download({action:'enqueue',recording_id:row.recording,allow_metered:false})">
        <Download :size="20" />
      </UiIconButton>
      <UiIconButton :label="t('androidMobile.removeTrack')" :disabled="busy || loading" @click="remove(row.itemId)">
        <Trash2 :size="20" />
      </UiIconButton>
    </div>
    <div v-if="next !== null" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.page {
  display: grid;
  gap: var(--space-sm);
}

.hero {
  display: grid;
  grid-template-columns: minmax(0, 132px) minmax(0,1fr);
  gap: 14px;
  padding: 14px;
  border: 1px solid var(--glass-border);
  border-radius: 24px;
  background: var(--fill-panel);
}

.artwork {
  display: grid;
  place-items: center;
  aspect-ratio: 1;
  background: var(--color-field);
  color: var(--color-text-secondary);
  border-radius: 16px;
}

.heading {
  display: grid;
  align-content: center;
  min-inline-size: 0;
  gap: 4px;
}

.heading h2 {
  margin: 0;
  overflow-wrap: anywhere;

  @include type.text-heading(title);
}

.heading span, .text span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px;
  grid-column: 1 / -1;
}

.actions button, .row > button {
  min-block-size: 48px;
}

.row {
  display: flex;
  align-items: center;
  gap: 4px;
}

.track {
  display: flex;
  align-items: center;
  gap: 10px;
  flex: 1;
  min-inline-size: 0;
  background: transparent;
  border: 0;
  padding: 0;
  color: inherit;

  @include type.text-inherit; @include type.text-align-start;
}

.icon {
  display: grid;
  place-items: center;
  flex: none;
  inline-size: 48px;
  block-size: 48px;
  border-radius: 10px;
  background: var(--color-field);
}

.text {
  display: grid;
  min-inline-size: 0;
}

.text strong, .text span {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.sentinel {
  block-size: 1px;
}
</style>
