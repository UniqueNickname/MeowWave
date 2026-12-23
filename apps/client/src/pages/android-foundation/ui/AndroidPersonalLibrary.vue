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
    <div :class="$style.heading">
      <h2>{{ t('androidMobile.library') }}</h2>
      <UiIconButton v-if="home" :label="t('androidMobile.library')" @click="$emit('playlists')">
        <ChevronRight />
      </UiIconButton>
      <UiIconButton v-else :label="t('androidMobile.newPlaylist')" @click="modal = true">
        <Plus />
      </UiIconButton>
    </div>
    <div v-if="!home" :class="$style.filters">
      <UiButton v-for="value in filters" :key="value" :variant="filter === value ? 'primary' : 'soft'" @click="filter = value">
        {{ t(`androidMobile.${value}`) }}
      </UiButton>
    </div>
    <template v-if="home || filter === 'all' || filter === 'playlists'">
      <div :class="$style.collections">
        <button type="button" :class="$style.row" @click="$emit('liked')">
          <span :class="[$style.cover,$style.favorite]"><Heart fill="currentColor" /></span>
          <span :class="$style.text"><strong>{{ t('androidMobile.liked') }}</strong><span>{{ likes }}</span></span>
        </button>
        <button type="button" :class="$style.row" @click="$emit('saved')">
          <span :class="[$style.cover,$style.saved]"><Download /></span>
          <span :class="$style.text"><strong>{{ t('androidMobile.saved') }}</strong><span>{{ downloads }}</span></span>
        </button>
      </div>
      <div :class="$style.heading">
        <h2>{{ t('androidMobile.yourPlaylists') }}</h2>
        <UiIconButton v-if="home" :label="t('androidMobile.playlists')" @click="$emit('playlists')">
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
          <span :class="$style.cover"><AndroidMobileCover kind="playlist" :recording-id="row.cover" /></span><span :class="$style.text"><strong>{{ row.title }}</strong><span>{{ t('androidMobile.playlist') }} · {{ row.count }}</span></span>
        </button>
      </div>
      <div v-if="!home && next !== null" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
    </template>
    <AndroidSavedShelf v-if="home || filter === 'all' || filter === 'albums'" kind="save_album" :home="home" :show-empty="filter === 'albums'" @open="(id,title) => $emit('release',id,title)" />
    <AndroidSavedShelf v-if="home || filter === 'all' || filter === 'artists'" kind="follow_artist" :home="home" :show-empty="filter === 'artists'" @open="(id,name) => $emit('artist',id,name)" />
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

.library {
  display: grid;
  gap: var(--space-sm);
}

.heading {
  display: flex;
  align-items: center;
  justify-content: space-between;
  min-block-size: 48px;
}

.heading h2, .form h2 {
  margin: 0;

  @include type.text-heading(section);
}

.collections {
  display: grid;
  gap: 6px;
}

.row {
  display: flex;
  align-items: center;
  gap: 0;
  padding: 6px 0;
  border: 0;
  background: transparent;
  color: inherit;
  min-inline-size: 0;
  min-block-size: 62px;

  @include type.text-inherit; @include type.text-align-start;
}

.cover {
  display: grid;
  flex: none;
  place-items: center;
  background: var(--color-field);
  color: var(--color-text-secondary);
  inline-size: 48px;
  block-size: 48px;
  border-radius: 12px;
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
}

.text strong, .text span {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.text strong {
  @include type.text-style(action);
}

.text span {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.home .collections {
  display: flex;
  gap: 0;
  overflow-x: auto;
  margin-inline-end: -16px;
  padding-inline-end: 16px;
}

.home .row {
  flex: 0 0 150px;
  display: grid;
  align-content: start;
  gap: 6px;
  padding: 0;
}

.home .cover {
  inline-size: 150px;
  block-size: 150px;
  border-radius: 16px;
}

.home .cover svg {
  inline-size: 40px;
  block-size: 40px;
}

.filters {
  display: grid;
  grid-template-columns: repeat(2,minmax(0,1fr));
  gap: 6px;
}

.filters button {
  min-block-size: 48px;
}

.sentinel {
  block-size: 1px;
}

.form {
  display: grid;
  gap: var(--space-md);
}

.row > * + * {
  margin-inline-start: 14px;
}

.home .collections > * + * {
  margin-inline-start: 14px;
}

.home .row > * + * {
  margin-inline-start: 0;
}
</style>
