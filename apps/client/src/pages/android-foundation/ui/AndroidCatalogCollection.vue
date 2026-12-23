<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidArtist, AndroidDownloadControl, AndroidPlaybackSource, AndroidRelease, AndroidTrack } from '../../../shared/platform'
import { Check, Download, Filter, Play, Plus, Radio, Search, Shuffle } from '@lucide/vue'
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount, androidBrowse } from '../../../shared/platform'
import { UiButton, UiField, UiIconButton, UiModal } from '../../../shared/ui'
import { useMobilePage } from '../model/useMobilePage'
import AndroidMobileCover from './AndroidMobileCover.vue'
import AndroidMobileTracks from './AndroidMobileTracks.vue'

const props = defineProps<{ kind: 'artist' | 'release', id: string, busy: boolean, queue: (source: AndroidPlaybackSource, shuffle?: boolean, start?: string) => Promise<void>, download: (command: AndroidDownloadControl) => Promise<void> }>()
defineEmits<{ artist: [id: string, name: string], release: [id: string, title: string], actions: [track: AndroidTrack], radio: [id: string, name: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const artist = ref<AndroidArtist>()
const release = ref<AndroidRelease>()
const personal = ref(false)
const personalBusy = ref(false)
const failed = ref(false)
const filter = ref<'all' | 'albums' | 'singles' | 'guests'>('all')
const filterOpen = ref(false)
const searchOpen = ref(false)
const query = ref('')
const tab = ref<'releases' | 'tracks'>(props.kind === 'artist' ? 'releases' : 'tracks')
const source = computed<AndroidPlaybackSource>(() => props.kind === 'artist' ? { source: 'artist', artist_id: props.id } : { source: 'release', release_id: props.id })
const collectionKind = computed(() => props.kind === 'artist' ? 'follow_artist' as const : 'save_album' as const)
const collectionId = computed(() => props.kind === 'artist' ? props.id : release.value?.group_id)
const title = computed(() => artist.value?.name ?? release.value?.title ?? '')
const releases = useMobilePage(cursor => androidBrowse.artistReleases(props.id,cursor), row => row.id)
const tracks = useMobilePage(cursor => props.kind === 'artist' ? androidBrowse.artistTracks(props.id,cursor) : androidBrowse.releaseTracks(props.id,cursor), row => `${row.id}:${row.disc ?? 0}:${row.position ?? 0}`)
const { rows: albumRows, next: albumNext, busy: albumBusy, error: albumError, sentinel: albumSentinel, load: loadAlbums } = releases
const { rows: trackRows, next: trackNext, busy: trackBusy, error: trackError, sentinel: trackSentinel, load: loadTracks } = tracks
const visibleAlbums = computed(() => albumRows.value.filter(row => {
  const match = row.title.toLocaleLowerCase().includes(query.value.toLocaleLowerCase())
  const primary = row.artists?.some(person => person.id === props.id)
  return match && (filter.value === 'all' || (filter.value === 'guests' ? !primary : filter.value === 'albums' ? primary && row.type === 'album' : primary && ['single','ep'].includes(row.type.toLocaleLowerCase())))
}))
let tracksLoaded = false
async function metadata() {
  failed.value = false
  try {
    if (props.kind === 'artist') artist.value = await androidBrowse.artist(props.id)
    else release.value = await androidBrowse.release(props.id)
    if (!title.value) throw new Error('not found')
    if (collectionId.value) personal.value = (await androidAccount.collectionState(collectionKind.value, collectionId.value)).active
  } catch { failed.value = true }
}
async function toggle() {
  const id = collectionId.value
  if (!id || personalBusy.value) return
  personalBusy.value = true
  try { personal.value = (await androidAccount.setCollection(collectionKind.value, id, !personal.value)).active }
  catch { failed.value = true }
  finally { personalBusy.value = false }
}
function toggleSearch() { searchOpen.value = !searchOpen.value; if (!searchOpen.value) query.value = '' }
function selectTab(value: 'releases' | 'tracks') {
  tab.value = value
  if (value === 'tracks' && !tracksLoaded) { tracksLoaded = true; void loadTracks(true) }
}
onMounted(() => {
  void metadata()
  if (props.kind === 'artist') void loadAlbums(true)
  else { tracksLoaded = true; void loadTracks(true) }
})
</script>

<template>
  <section :class="$style.page">
    <div :class="[$style.hero,{[$style['artist-hero']]:kind === 'artist'}]">
      <div :class="$style.artwork">
        <AndroidMobileCover :id="id" :kind="kind" />
      </div>
      <div :class="$style.heading">
        <span v-if="kind === 'release'">{{ t('androidMobile.album') }}</span><h2>{{ title }}</h2>
        <span v-if="kind === 'artist'">{{ albumNext === null && !albumBusy ? t('androidMobile.releaseCount',{count:albumRows.length}) : t('androidMobile.artist') }}</span>
        <div v-if="release?.artists?.length" :class="$style.artists">
          <button v-for="person in release.artists" :key="person.id" type="button" @click="$emit('artist',person.id,person.name)">
            {{ person.name }}
          </button>
        </div>
        <span v-if="release?.release_date">{{ release.release_date.slice(0,4) }}</span>
      </div>
      <div :class="$style.actions">
        <UiButton variant="primary" :aria-label="t('androidPlayer.playAll')" :disabled="busy || !title" @click="queue(source)">
          <Play :size="18" />{{ t('androidPlayer.play') }}
        </UiButton>
        <UiIconButton :label="t('androidPlayer.shuffleAll')" :disabled="busy || !title" @click="queue(source,true)">
          <Shuffle />
        </UiIconButton>
        <UiIconButton v-if="kind === 'release'" :label="t('androidMobile.downloadAlbum')" :disabled="busy || !title" @click="download({action:'enqueue_release',release_id:id,allow_metered:false})">
          <Download />
        </UiIconButton>
        <UiIconButton v-if="kind === 'artist'" :label="t('androidPersonal.openRadio')" :disabled="!title" @click="$emit('radio',id,title)">
          <Radio />
        </UiIconButton>
        <UiButton v-if="kind === 'artist'" :variant="personal ? 'soft' : 'ghost'" :disabled="personalBusy || !collectionId" @click="toggle">
          <Check v-if="personal" :size="18" /><Plus v-else :size="18" />{{ t(personal ? 'androidMobile.unfollow' : 'androidMobile.follow') }}
        </UiButton>
        <UiIconButton v-else :label="t(personal ? 'androidMobile.removeAlbum' : 'androidMobile.saveAlbum')" :pressed="personal" :disabled="personalBusy || !collectionId" @click="toggle">
          <Check v-if="personal" /><Plus v-else />
        </UiIconButton>
      </div>
    </div>
    <p v-if="failed" role="alert">
      {{ t('androidMobile.error') }} <UiButton @click="metadata">
        {{ t('authRetry') }}
      </UiButton>
    </p>
    <div :class="$style.panel">
      <div v-if="kind === 'artist'" :class="$style.tabs">
        <button type="button" :aria-pressed="tab === 'releases'" @click="selectTab('releases')">
          {{ t('androidMobile.discography') }}
        </button>
        <button type="button" :aria-pressed="tab === 'tracks'" @click="selectTab('tracks')">
          {{ t('androidMobile.tracks') }}
        </button>
      </div>
      <h2 v-else :class="$style['list-heading']">
        {{ t('androidMobile.albumTracks') }}
      </h2>
      <template v-if="tab === 'releases'">
        <div :class="$style.filters">
          <template v-if="!searchOpen">
            <UiButton :variant="filter === 'all' ? 'primary' : 'soft'" @click="filter = 'all'">
              {{ t('androidMobile.all') }}
            </UiButton>
            <UiButton :variant="filter === 'albums' ? 'primary' : 'soft'" @click="filter = 'albums'">
              {{ t('androidMobile.albums') }}
            </UiButton>
            <UiIconButton :label="t('androidMobile.releaseFilter')" :pressed="filter === 'singles' || filter === 'guests'" @click="filterOpen = true">
              <Filter :size="20" />
            </UiIconButton>
          </template>
          <UiField v-else id="mobile-artist-search" v-model="query" :label="t('androidMobile.filterSearch')" />
          <UiIconButton :label="t('androidMobile.filterSearch')" :pressed="searchOpen" @click="toggleSearch">
            <Search :size="20" />
          </UiIconButton>
        </div>
        <UiModal :open="filterOpen" size="sheet" @close="filterOpen = false">
          <div :class="$style['filter-sheet']">
            <UiButton v-for="value in (['all','albums','singles','guests'] as const)" :key="value" :variant="filter === value ? 'primary' : 'soft'" @click="filter = value;filterOpen = false">
              {{ t(`androidMobile.${value}`) }}
            </UiButton>
          </div>
        </UiModal>
        <p v-if="albumError" role="alert">
          {{ t('androidMobile.error') }} <UiButton @click="loadAlbums(true)">
            {{ t('authRetry') }}
          </UiButton>
        </p>
        <p v-else-if="albumBusy && !albumRows.length" role="status">
          {{ t('androidMobile.loading') }}
        </p>
        <p v-else-if="!visibleAlbums.length && albumNext === null">
          {{ t('androidMobile.noResults') }}
        </p>
        <div :class="$style.grid">
          <button v-for="row in visibleAlbums" :key="row.id" type="button" :class="$style.card" @click="$emit('release',row.id,row.title)">
            <AndroidMobileCover :id="row.id" kind="release" /><strong>{{ row.title }}</strong><span>{{ row.release_date?.slice(0,4) }}</span>
          </button>
        </div>
        <div v-if="albumNext !== null" ref="albumSentinel" :class="$style.sentinel" aria-hidden="true" />
      </template>
      <template v-else>
        <p v-if="trackError" role="alert">
          {{ t('androidMobile.error') }} <UiButton @click="loadTracks(true)">
            {{ t('authRetry') }}
          </UiButton>
        </p>
        <p v-else-if="trackBusy && !trackRows.length" role="status">
          {{ t('androidMobile.loading') }}
        </p>
        <p v-else-if="!trackRows.length">
          {{ t('androidMobile.noTracks') }}
        </p>
        <AndroidMobileTracks :rows="trackRows" :busy="busy" @play="row => queue(source,false,row.id)" @actions="row => $emit('actions',row)" />
        <div v-if="trackNext !== null" ref="trackSentinel" :class="$style.sentinel" aria-hidden="true" />
      </template>
    </div>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.page {
  display: grid;
  gap: 14px;
}

.hero {
  display: grid;
  grid-template-columns: minmax(0,132px) minmax(0,1fr);
  align-items: center;
  gap: 14px;
  padding: 14px;
  border: 1px solid var(--glass-border);
  border-radius: 24px;
  background: var(--fill-panel);
}

.artist-hero {
  grid-template-columns: 74px minmax(0,1fr);
  padding: 12px;
  gap: 8px;
  min-block-size: 152px;
}

.heading {
  display: grid;
  min-inline-size: 0;
  gap: 4px;
}

.heading h2 {
  margin: 0;
  overflow-wrap: anywhere;

  @include type.text-heading(title);
}

.heading span, .card span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.artists {
  display: flex;
  flex-wrap: wrap;
}

.artists button {
  color: var(--color-text-secondary);
  border: 0;
  background: transparent;
  padding: 0 6px 0 0;
  min-block-size: 32px;

  @include type.text-style(secondary);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0;
  grid-column: 1 / -1;
}

.actions button {
  min-block-size: 48px;
}

.tabs {
  display: flex;
  gap: 0;
  overflow-x: auto;
  border-block-end: 1px solid var(--color-border);
}

.tabs button {
  flex: 1;
  min-block-size: 48px;
  border: 0;
  background: transparent;
  padding: 0;
  color: var(--color-text-secondary);
  border-block-end: 2px solid transparent;

  @include type.text-style(action); @include type.text-weight(bold);
}

.tabs button[aria-pressed='true'] {
  color: var(--color-text-primary);
  border-block-end-color: var(--color-accent);
}

.grid {
  display: grid;
  grid-template-columns: repeat(2,minmax(0,1fr));
  gap: 22px;
}

.card {
  display: grid;
  gap: 4px;
  min-inline-size: 0;
  padding: 0;
  background: transparent;
  border: 0;
  color: inherit;

  @include type.text-inherit; @include type.text-align-start;
}

.card strong, .card span {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.panel {
  display: grid;
  gap: 6px;
  padding: 8px 17px 16px;
  border: 1px solid var(--glass-border);
  border-radius: 24px;
  background: var(--fill-panel);
}

.list-heading {
  margin: 0;
  min-block-size: 30px;

  @include type.text-heading(section);
}

.filters {
  display: flex;
  align-items: center;
  gap: 0;
  min-block-size: 48px;
}

.filters > button {
  min-block-size: 48px;
}

.filters > :not(button) {
  flex: 1;
  min-inline-size: 0;
}

.filter-sheet {
  display: grid;
  gap: 8px;
}

.sentinel {
  block-size: 1px;
}

.actions > * + * {
  margin-inline-start: 4px;
}

.tabs > * + * {
  margin-inline-start: 8px;
}

.filters > * + * {
  margin-inline-start: 4px;
}
</style>
