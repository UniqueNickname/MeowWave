<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidPlaybackSource, AndroidRecommendation, AndroidRecommendationItem, AndroidStation, AndroidTrack } from '../../../shared/platform'
import { Download, Play, Plus, Shuffle } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidPersonal } from '../../../shared/platform'
import { UiButton, UiField, UiIconButton, UiModal } from '../../../shared/ui'
import { collectionContext, personalOperationId, personalTracks } from '../model/androidPersonalPresentation'
import AndroidMobileCover from './AndroidMobileCover.vue'
import AndroidMobileTracks from './AndroidMobileTracks.vue'

const props = defineProps<{ id: string, title: string, kind?: AndroidRecommendation['kind'], seedKind?: AndroidStation['seed_kind'], autoPlay?: boolean, offline?: boolean, busy: boolean, queue: (source: AndroidPlaybackSource, shuffle?: boolean, start?: string) => Promise<void> }>()
const emit = defineEmits<{ actions: [track: AndroidTrack], release: [id: string,title: string], saved: [] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<AndroidRecommendationItem[]>([])
const collection = ref<AndroidRecommendation>()
const stationId = ref<string>()
const snapshotRevision = ref<number>()
const loading = ref(true)
const failed = ref(false)
const cached = ref(false)
const save = ref(false)
const saveBusy = ref(false)
const saveError = ref(false)
const saved = ref(false)
const draft = ref('')
const radioId = personalOperationId()
let saveOperation: { title: string, id: string } | undefined
let generation = 0
let playedOnOpen = false
const tracks = computed(() => personalTracks(items.value))
const releases = computed(() => items.value.flatMap(row => row.release ? [row.release] : []))
const coverTracks = computed(() => tracks.value.slice(0,3))
const displayTitle = computed(() => props.kind === 'daily_mix' && collection.value ? new Date(collection.value.published_at).toLocaleDateString(locale.value,{ weekday:'long' }) : props.title)
const source = computed<AndroidPlaybackSource | undefined>(() => tracks.value.length ? { source: 'personal', recording_ids: tracks.value.map(row => row.id), collection_id: stationId.value ?? props.id, context_kind: props.seedKind ? 'radio' : collectionContext(props.kind ?? 'daily_mix') } : undefined)
async function load() {
  const token = ++generation
  loading.value = true
  failed.value = false
  async function fetch(cacheOnly: boolean) {
    if (props.seedKind) {
      const radio = await androidPersonal.radio(props.seedKind,props.id,radioId,cacheOnly)
      if (token !== generation) return
      items.value = radio.items
      stationId.value = radio.station_id
      snapshotRevision.value = radio.snapshot_revision
      cached.value = radio.cached === true
    } else {
      const result: AndroidRecommendationItem[] = []
      const seen = new Set<string>()
      let cursor: string | null = null
      let published: AndroidRecommendation | undefined
      let fromCache = false
      do {
        const page = await androidPersonal.items(props.id,cursor,cacheOnly)
        if (token !== generation) return
        result.push(...page.items)
        published ??= page.collection
        fromCache ||= page.cached === true
        cursor = page.next_cursor ?? null
        if (cursor && (seen.has(cursor) || result.length > 1000)) throw new Error('incomplete')
        if (cursor) seen.add(cursor)
      } while (cursor)
      items.value = result
      collection.value = published
      cached.value = fromCache
    }
  }
  await fetch(true).catch(() => undefined)
  if (token !== generation) return
  try { if (!props.offline) await fetch(false); else if(!items.value.length) failed.value=true }
  catch { if (!items.value.length) failed.value = true }
  finally {
    if (token === generation) {
      loading.value = false
      if (props.autoPlay && !playedOnOpen && source.value) { playedOnOpen = true; play() }
    }
  }
}
function play(shuffle = false, start?: string) { if (source.value) void props.queue(source.value,shuffle,start) }
function openSave() { draft.value = props.title; saveError.value = false; save.value = true }
async function savePlaylist() {
  const title = draft.value.trim()
  if (!title || saveBusy.value) return
  if (saveOperation?.title !== title) saveOperation = { title, id: personalOperationId() }
  saveBusy.value = true
  saveError.value = false
  try {
    if (props.seedKind) {
      if (!stationId.value || !snapshotRevision.value) throw new Error('unavailable')
      await androidPersonal.saveRadio(stationId.value,snapshotRevision.value,title,saveOperation.id)
    } else await androidPersonal.saveCollection(props.id,title,saveOperation.id)
    save.value = false
    saved.value = true
    emit('saved')
  } catch { saveError.value = true }
  finally { saveBusy.value = false }
}
onMounted(() => { void load() })
onUnmounted(() => { generation++ })
</script>

<template>
  <div :class="$style.page">
    <section :class="$style.hero">
      <div :class="$style.art">
        <AndroidMobileCover v-for="(row,index) in coverTracks" :id="row.id" :key="row.id" kind="recording" :style="{ transform:`translateX(${index * 24}px)` }" />
        <AndroidMobileCover v-if="!coverTracks.length" :id="seedKind ? id : undefined" :kind="seedKind ?? 'playlist'" />
      </div>
      <div :class="$style.info">
        <h2>{{ displayTitle }}</h2>
        <span>{{ [...new Set(tracks.flatMap(row => row.artists.map(artist => artist.name)))].slice(0,3).join(', ') }}</span>
        <span>{{ tracks.length ? t('androidPersonal.trackCount',{count:tracks.length}) : t('androidMobile.releaseCount',{count:releases.length}) }}</span>
      </div>
      <div v-if="source" :class="$style.buttons">
        <UiButton variant="primary" :disabled="busy" @click="play()">
          <Play :size="18" />{{ t('androidPlayer.play') }}
        </UiButton>
        <UiIconButton :label="t('androidPlayer.shuffleAll')" :disabled="busy" @click="play(true)">
          <Shuffle />
        </UiIconButton>
        <UiButton variant="soft" :disabled="cached || saved" @click="openSave">
          <Plus :size="18" />{{ t(saved ? 'androidPersonal.saved' : 'androidPersonal.savePlaylist') }}
        </UiButton>
      </div>
    </section>
    <p v-if="cached" role="status">
      {{ t('androidPersonal.cached') }}
    </p>
    <p v-if="loading && !items.length" role="status">
      {{ t('androidMobile.loading') }}
    </p>
    <p v-else-if="failed" role="alert">
      {{ t('androidPersonal.unavailable') }} <UiButton @click="load">
        {{ t('authRetry') }}
      </UiButton>
    </p>
    <section v-else :class="$style.panel">
      <h2>{{ t(seedKind ? 'androidPersonal.stationTracks' : 'androidMobile.tracks') }}</h2>
      <AndroidMobileTracks v-if="tracks.length" :rows="tracks" :busy="busy" @play="row => play(false,row.id)" @actions="row => emit('actions',row)" />
      <div v-if="releases.length" :class="$style.releases">
        <button v-for="row in releases" :key="row.id" type="button" @click="emit('release',row.id,row.title)">
          <AndroidMobileCover :id="row.id" kind="release" /><strong>{{ row.title }}</strong>
        </button>
      </div>
      <p v-if="!items.length">
        {{ t('androidMobile.noTracks') }}
      </p>
    </section>
    <UiModal :open="save" size="sheet" @close="save = false">
      <form :class="$style.form" @submit.prevent="savePlaylist">
        <h2>{{ t('androidPersonal.savePlaylist') }}</h2><UiField id="mobile-personal-title" v-model="draft" :label="t('androidMobile.name')" :max-length="200" />
        <p v-if="saveError" role="alert">
          {{ t('androidPersonal.unavailable') }}
        </p>
        <UiButton variant="primary" type="submit" :disabled="saveBusy || !draft.trim()">
          <Download :size="18" />{{ t('androidPersonal.save') }}
        </UiButton>
      </form>
    </UiModal>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.page,.form {
  display:grid;
  gap:12px;
}

.hero {
  display:grid;
  grid-template-columns: minmax(0,132px) minmax(0,1fr);
  gap:12px;
  align-items:center;
}

.hero,.panel {
  background:var(--fill-panel);
  border:1px solid var(--glass-border);
  border-radius:24px;
  padding:14px;
}

.art {
  position:relative;
  min-block-size:94px;
}

.art > span {
  position:absolute;
  inline-size:88px;
  inset-block-start:0;
  inset-inline-start:0;
  box-shadow:0 3px 12px #0006;
}

.info {
  display:grid;
  gap:5px;
  min-inline-size:0;
}

.info h2,.panel h2,.form h2 {
  margin:0;

  @include type.text-heading(section);
}

.info > span {
  color:var(--color-text-secondary);

  @include type.text-style(secondary);
}

.buttons {
  grid-column:1/-1;
  display:flex;
  flex-wrap:wrap;
  gap:0;
  align-items:center;
}

.panel {
  display:grid;
  gap:8px;
}

.releases {
  display:grid;
  grid-template-columns:repeat(2,minmax(0,1fr));
  gap:12px;
}

.releases button {
  display:grid;
  gap:6px;
  min-inline-size:0;
  border:0;
  background:transparent;
  color:inherit;
  padding:0;

  @include type.text-inherit; @include type.text-align-start;
}

.releases strong {
  overflow:hidden;
  white-space:nowrap;
  text-overflow:ellipsis;
}

.buttons > * + * {
  margin-inline-start: 8px;
}

@supports not (aspect-ratio: 1) {
  .art > span {
    padding-top: 88px;
    top: 0;
    left: 0;
  }
}
</style>
