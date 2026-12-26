<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ChevronRight, Download, Heart, Plus } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount } from '../../../shared/platform'
import { UiButton, UiField, UiIconButton, UiModal } from '../../../shared/ui'

import AndroidMobileCover from './AndroidMobileCover.vue'
import AndroidSavedShelf from './AndroidSavedShelf.vue'

const props = defineProps<{ home: boolean, count: number, likes: number, downloads: number }>()
const emit = defineEmits<{ liked: [], saved: [], playlists: [], playlist: [id: string, title: string], artist: [id: string, name: string], release: [id: string, title: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
interface Playlist { id: string, title: string, count: number, cover?: string }
const filter = ref<'all' | 'playlists' | 'albums' | 'artists'>('all')
const filters = ['all','playlists','albums','artists'] as const
const lists = ref<Playlist[]>([])
const next = ref<number | null>(null)
const loading = ref(false)
const failed = ref(false)
const creating = ref(false)
const name = ref('')
const modal = ref(false)
const sentinel = ref<HTMLElement>()
let generation = 0
let observer: IntersectionObserver | undefined
const visible = computed(() => props.home ? lists.value.slice(0, 8) : lists.value)
async function load(reset = false) {
  if (!reset && (loading.value || next.value === null)) return
  const token = ++generation
  loading.value = true
  failed.value = false
  try {
    const page = await androidAccount.playlistList(reset ? 0 : next.value ?? 0, 20)
    if (token !== generation) return
    const known = new Set(reset ? [] : lists.value.map(row => row.id))
    const rows = page.items.flatMap(row => {
      if (typeof row.id !== 'string' || typeof row.title !== 'string' || known.has(row.id)) return []
      known.add(row.id)
      return [{ id: row.id, title: row.title, count: Number(row.item_count) || 0, cover: typeof row.cover_recording_id === 'string' ? row.cover_recording_id : undefined }]
    })
    lists.value = reset ? rows : [...lists.value, ...rows]
    next.value = page.next_offset === next.value && !reset ? null : page.next_offset
  } catch { if (token === generation) failed.value = true }
  finally { if (token === generation) loading.value = false }
}
async function create() {
  const title = name.value.trim()
  if (!title || creating.value) return
  creating.value = true
  try {
    const result = await androidAccount.playlistMutate(null, { action: 'create', title })
    if (result.conflict) throw new Error('conflict')
    modal.value = false
    name.value = ''
    await load(true)
    emit('playlist', result.playlist_id, title)
  } catch { failed.value = true }
  finally { creating.value = false }
}
onMounted(() => {
  observer = new IntersectionObserver(records => { if (records.some(row => row.isIntersecting)) void load() }, { rootMargin: '120px' })
  void load(true)
})
watch(sentinel, (current, previous) => {
  if (previous) observer?.unobserve(previous)
  if (current) observer?.observe(current)
})
watch(() => props.count, () => { void load(true) })
onUnmounted(() => { observer?.disconnect(); generation++ })
</script>

<template>
  <div :class="[$style.library, { [$style.home]: home }]">
    <div v-if="!home" :class="$style.toolbar">
      <div :class="$style.filters" :aria-label="t('androidMobile.library')">
        <UiButton v-for="value in filters" :key="value" :variant="filter === value ? 'primary' : 'soft'" :aria-pressed="filter === value" @click="filter = value">
          {{ t(`androidMobile.${value}`) }}
        </UiButton>
      </div>
      <UiIconButton :label="t('androidMobile.newPlaylist')" @click="modal = true">
        <Plus />
      </UiIconButton>
    </div>
    <template v-if="home || filter === 'all' || filter === 'playlists'">
      <div v-if="!home" :class="$style.collections">
        <button type="button" :class="$style.row" @click="$emit('liked')">
          <span :class="[$style.cover,$style.favorite]"><Heart fill="currentColor" /></span>
          <span :class="$style.text"><strong>{{ t('androidMobile.liked') }}</strong><span>{{ t('androidPersonal.trackCount',{count:likes}) }}</span></span>
          <ChevronRight :class="$style.chevron" :size="20" />
        </button>
        <button type="button" :class="$style.row" @click="$emit('saved')">
          <span :class="[$style.cover,$style.saved]"><Download /></span>
          <span :class="$style.text"><strong>{{ t('androidMobile.saved') }}</strong><span>{{ t('androidPersonal.trackCount',{count:downloads}) }}</span></span>
          <ChevronRight :class="$style.chevron" :size="20" />
        </button>
      </div>
      <div v-if="home" :class="$style.heading">
        <h2>{{ t('androidMobile.playlists') }}</h2>
        <UiIconButton :label="t('androidMobile.playlists')" @click="$emit('playlists')">
          <ChevronRight />
        </UiIconButton>
      </div>
      <p v-if="failed" role="alert">
        {{ t('androidMobile.error') }} <UiButton @click="load(true)">
          {{ t('authRetry') }}
        </UiButton>
      </p>
      <p v-else-if="loading && !lists.length" role="status">
        {{ t('androidMobile.loading') }}
      </p>
      <p v-else-if="!lists.length">
        {{ t('androidMobile.emptyPlaylists') }}
      </p>
      <div :class="$style.collections">
        <button v-for="row in visible" :key="row.id" type="button" :class="$style.row" @click="$emit('playlist',row.id,row.title)">
          <span :class="$style.cover"><AndroidMobileCover kind="playlist" :recording-id="row.cover" /></span><span :class="$style.text"><strong>{{ row.title }}</strong><span>{{ t('androidPersonal.trackCount',{count:row.count}) }}</span></span>
          <ChevronRight v-if="!home" :class="$style.chevron" :size="20" />
        </button>
      </div>
      <div v-if="!home && next !== null" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
    </template>
    <AndroidSavedShelf v-if="!home && (filter === 'all' || filter === 'artists')" kind="follow_artist" :home="home" :show-empty="filter === 'artists'" @open="(id,name) => $emit('artist',id,name)" />
    <AndroidSavedShelf v-if="!home && (filter === 'all' || filter === 'albums')" kind="save_album" :home="home" :show-empty="filter === 'albums'" @open="(id,title) => $emit('release',id,title)" />
  </div>
  <UiModal :open="modal" @close="modal = false">
    <form :class="$style.form" @submit.prevent="create">
      <h2>{{ t('androidMobile.newPlaylist') }}</h2>
      <UiField id="mobile-playlist-name" v-model="name" :label="t('androidMobile.name')" required :max-length="128" />
      <UiButton type="submit" variant="primary" :disabled="creating || !name.trim()">
        {{ t('androidMobile.create') }}
      </UiButton>
      <UiButton variant="ghost" @click="modal = false">
        {{ t('devicePairCancel') }}
      </UiButton>
    </form>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;
@use './mobile-browse' as browse;

.library {
  @include browse.panel(12px 14px);

  display: grid;
  gap: 0;
  min-inline-size: 0;
}

.home {
  border: 0;
  border-radius: 0;
  padding: 0;
  background: transparent;
  gap: 4px;
}

.heading {
  display: flex;
  align-items: center;
  justify-content: space-between;
  min-block-size: 34px;
}

.heading h2, .form h2 {
  margin: 0;

  @include type.text-heading(section);
}

.collections {
  display: grid;
}

.row {
  display: flex;
  align-items: center;
  padding: 6px 0;
  border: 0;
  background: transparent;
  color: inherit;
  min-inline-size: 0;
  min-block-size: 62px;

  @include type.text-inherit;
  @include type.text-align-start;
}

.cover {
  display: grid;
  flex: none;
  place-items: center;
  background: var(--color-field);
  color: var(--color-text-secondary);
  inline-size: 48px;
  block-size: 48px;
  border-radius: 10px;

  --mobile-cover-radius: 10px;
}

.favorite {
  background: var(--fill-favorite);
  color: var(--color-text-primary);
}

.saved {
  background: var(--fill-accent);
  color: var(--color-on-accent);
}

.text {
  display: grid;
  gap: 2px;
  min-inline-size: 0;
  flex: 1;
  margin-inline-start: 14px;
}

.text strong, .text span {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.text strong {
  @include type.text-style(action);
  @include type.text-weight(bold);
}

.text span {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.chevron {
  color: var(--color-text-secondary);
  flex: none;
  margin-inline: 8px;
}

.home .collections {
  @include browse.rail;
}

.home .row {
  display: grid;
  align-content: start;
  gap: 6px;
  padding: 0;
}

.home .cover {
  --mobile-cover-radius: 16px;

  inline-size: 150px;
  block-size: 150px;
  border-radius: 16px;
}

.home .text {
  margin-inline-start: 0;
}

.toolbar {
  display: flex;
  align-items: center;
  min-inline-size: 0;
  margin-block-end: 8px;
}

.filters {
  display: flex;
  flex: 1;
  min-inline-size: 0;
  overflow-x: auto;
  scrollbar-width: none;
}

.filters button {
  flex: none;
  min-block-size: 48px;
  border-radius: var(--radius-pill);
}

.filters button + button {
  margin-inline-start: 8px;
}

.toolbar > button {
  min-inline-size: 48px;
  min-block-size: 48px;
  border-radius: 50%;
  color: var(--color-text-primary);
}

.sentinel {
  block-size: 1px;
}

.form {
  display: grid;
  gap: var(--space-md);
}
</style>
