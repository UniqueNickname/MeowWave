<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidArtist, AndroidDownloadControl, AndroidDownloadRow, AndroidPlaybackSource, AndroidRelease, AndroidTrack, DiscoveryResult } from '../../../shared/platform'
import type { AlbumCard } from '../model/mobileDiscography'
import { Check, Download, Filter, Heart, Play, Plus, Radio, Search, Shuffle } from '@lucide/vue'
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount, androidBrowse } from '../../../shared/platform'
import { UiButton, UiField, UiIconButton, UiModal } from '../../../shared/ui'
import { albumTracks, artistAlbums, queueAlbum, resolveTrack } from '../model/mobileDiscography'
import { useMobilePage } from '../model/useMobilePage'
import AndroidMobileCover from './AndroidMobileCover.vue'
import AndroidMobileTracks from './AndroidMobileTracks.vue'

const props = defineProps<{ kind: 'artist' | 'release', id: string, busy: boolean, currentRecordingId?: string, downloadRows?: AndroidDownloadRow[], likedIds?: ReadonlySet<string>, queue: (source: AndroidPlaybackSource, shuffle?: boolean, start?: string) => Promise<void>, download: (command: AndroidDownloadControl) => Promise<void> }>()
const emit = defineEmits<{ artist: [id: string, name: string], release: [id: string, title: string], actions: [track: AndroidTrack], radio: [id: string, name: string] }>()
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
let releaseInfo: Promise<AndroidRelease>
const tracks = useMobilePage(cursor => props.kind === 'artist' ? androidBrowse.artistTracks(props.id,cursor) : albumTracks(props.id,cursor,releaseInfo), row => `${row.id}:${row.disc ?? 0}:${row.position ?? 0}`)
const { rows: catalogRows, next: albumNext, busy: albumBusy, error: albumError, sentinel: albumSentinel, load: loadAlbums } = releases
const { rows: trackRows, next: trackNext, busy: trackBusy, error: trackError, sentinel: trackSentinel, load: loadTracks } = tracks
const discovery = ref<DiscoveryResult>()
const discovering = ref(false)
const opening = ref(false)
const openFailed = ref(false)
const preparing = ref(false)

async function loadDiscography() {
  discovering.value = true
  try { discovery.value = await androidBrowse.discography(props.id) }
  catch { discovery.value = undefined }
  finally { discovering.value = false }
}

const albumRows = computed(() => artistAlbums(props.id,catalogRows.value,discovery.value))

async function selectAlbum(row: AlbumCard, play = false) {
  if (opening.value || props.busy) return
  opening.value = true
  openFailed.value = false
  try {
    const id = row.releaseId ?? (await androidBrowse.importAlbum(row.id)).id
    if (play) {
      const page = await albumTracks(id, null, Promise.resolve({ discovery_id: row.providerId }))
      await props.queue(page.items[0]?.providerId ? await queueAlbum(id,page.items) : { source: 'release', release_id: id })
    }
    else emit('release', id, row.title)
  } catch { openFailed.value = true }
  finally { opening.value = false }
}

const visibleAlbums = computed(() => albumRows.value.filter(row => {
  const match = row.title.toLocaleLowerCase().includes(query.value.toLocaleLowerCase())
  const primary = row.primary
  return match && (filter.value === 'all' || (filter.value === 'guests' ? !primary : filter.value === 'albums' ? primary && row.type === 'album' : primary && ['single','ep'].includes(row.type.toLocaleLowerCase())))
}))
let tracksLoaded = false
let prepared: { rows: AndroidTrack[], source: Awaited<ReturnType<typeof queueAlbum>> } | undefined

async function currentAlbum() {
  const rows = trackRows.value
  if (!rows[0]?.providerId) return undefined
  if (prepared?.rows !== rows) prepared = { rows, source: await queueAlbum(props.id,rows) }
  return prepared.source
}

async function playAlbum(shuffle = false, row?: AndroidTrack) {
  if (preparing.value || props.busy) return
  preparing.value = true
  openFailed.value = false
  try {
    const album = await currentAlbum()
    const start = album && row ? album.recording_ids[trackRows.value.indexOf(row)] : row?.id
    await props.queue(album ?? source.value,shuffle,start)
  } catch { openFailed.value = true }
  finally { preparing.value = false }
}

async function downloadAlbum() {
  if (preparing.value || props.busy || trackBusy.value || trackError.value) return
  preparing.value = true
  openFailed.value = false
  try {
    const ids = (await currentAlbum())?.recording_ids
    await props.download({ action: 'enqueue_release', release_id: props.id, recording_ids: ids, allow_metered: false })
  } catch { openFailed.value = true }
  finally { preparing.value = false }
}

async function actions(row: AndroidTrack) {
  try { emit('actions',await resolveTrack(row)) }
  catch { openFailed.value = true }
}

async function metadata() {
  failed.value = false
  try {
    if (props.kind === 'artist') artist.value = await androidBrowse.artist(props.id)
    else {
      releaseInfo = androidBrowse.release(props.id)
      release.value = await releaseInfo
    }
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
  if (props.kind === 'artist') {
    void loadAlbums(true)
    void loadDiscography()
  }
  else { tracksLoaded = true; void loadTracks(true) }
})
</script>

<template>
  <section :class="$style.page">
    <p v-if="openFailed" role="alert">
      {{ t('androidMobile.error') }}
    </p>
    <div :class="[$style.hero,{[$style['artist-hero']]:kind === 'artist'}]">
      <div :class="$style.artwork">
        <AndroidMobileCover :id="id" :kind="kind" />
      </div>
      <div :class="$style.heading">
        <div :class="$style['title-row']">
          <h2>{{ title }}</h2>
          <UiIconButton v-if="kind === 'artist'" :label="t('androidPersonal.openRadio')" :disabled="!title" @click="$emit('radio',id,title)">
            <Radio :size="20" />
          </UiIconButton>
        </div>
        <span v-if="kind === 'artist'">{{ albumNext === null && !albumBusy && !discovering ? t('androidMobile.releaseCount',{count:albumRows.length}) : t('androidMobile.artist') }}</span>
        <div v-if="release?.artists?.length" :class="$style.artists">
          <button v-for="person in release.artists" :key="person.id" type="button" @click="$emit('artist',person.id,person.name)">
            {{ person.name }}
          </button>
        </div>
        <span v-if="release">
          {{ [release.release_date?.slice(0,4), !trackBusy && trackNext === null ? t('androidPersonal.trackCount',{count:trackRows.length}) : undefined].filter(Boolean).join(' · ') }}
        </span>
      </div>
      <div :class="$style.actions">
        <UiButton variant="primary" :aria-label="t('androidPlayer.playAll')" :disabled="busy || preparing || !title || trackBusy" @click="playAlbum()">
          <Play :size="18" />{{ t('androidPlayer.play') }}
        </UiButton>
        <UiIconButton :label="t('androidPlayer.shuffleAll')" :disabled="busy || preparing || !title || trackBusy" @click="playAlbum(true)">
          <Shuffle />
        </UiIconButton>

        <UiButton v-if="kind === 'artist'" variant="soft" :aria-pressed="personal" :disabled="personalBusy || !collectionId" @click="toggle">
          <Check v-if="personal" :size="18" /><Plus v-else :size="18" />{{ t(personal ? 'androidMobile.unfollow' : 'androidMobile.follow') }}
        </UiButton>
        <UiIconButton v-else :label="t(personal ? 'androidMobile.removeAlbum' : 'androidMobile.saveAlbum')" :pressed="personal" :disabled="personalBusy || !collectionId" @click="toggle">
          <Heart :fill="personal ? 'currentColor' : 'none'" />
        </UiIconButton>
        <UiIconButton v-if="kind === 'release'" :label="t('androidMobile.downloadAlbum')" :disabled="busy || preparing || !title || trackBusy || trackError || !trackRows.length" @click="downloadAlbum">
          <Download />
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
          {{ t('androidMobile.popularTracks') }}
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

        <p v-if="albumError && !albumRows.length && !discovering" role="alert">
          {{ t('androidMobile.error') }} <UiButton @click="loadAlbums(true);loadDiscography()">
            {{ t('authRetry') }}
          </UiButton>
        </p>
        <p v-else-if="(albumBusy || discovering) && !albumRows.length" role="status">
          {{ t('androidMobile.loading') }}
        </p>
        <p v-else-if="!visibleAlbums.length && albumNext === null">
          {{ t('androidMobile.noResults') }}
        </p>
        <div :class="$style.grid">
          <article v-for="row in visibleAlbums" :key="row.id" :class="$style['release-card']">
            <button type="button" :class="$style.card" :disabled="opening" @click="selectAlbum(row)">
              <AndroidMobileCover :id="row.releaseId" :artist-id="id" :provider-id="row.providerId" kind="release" />
              <strong>{{ row.title }}</strong>
              <span>{{ [row.release_date?.slice(0,4), t(`albumEditor.${['album','single','ep','compilation'].includes(row.type.toLocaleLowerCase()) ? row.type.toLocaleLowerCase() : 'other'}`)].filter(Boolean).join(' · ') }}</span>
            </button>
            <UiIconButton :class="$style['card-play']" :label="t('androidPlayer.play')" :disabled="busy || opening" @click="selectAlbum(row,true)">
              <Play :size="17" fill="currentColor" />
            </UiIconButton>
          </article>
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
        <AndroidMobileTracks :rows="trackRows" :release-id="kind === 'release' ? id : undefined" :busy="busy || preparing" :current-recording-id="currentRecordingId" :download-rows="downloadRows" :liked-ids="likedIds" @play="row => playAlbum(false,row)" @actions="actions" />
        <div v-if="trackNext !== null" ref="trackSentinel" :class="$style.sentinel" aria-hidden="true" />
      </template>
    </div>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;
@use './mobile-browse' as browse;

.page {
  display: grid;
  gap: 14px;
}

.hero {
  @include browse.panel;

  display: grid;
  grid-template-columns: minmax(0,132px) minmax(0,1fr);
  align-items: center;
  gap: 16px 14px;
}

.artist-hero {
  grid-template-columns: 74px minmax(0,1fr);
  gap: 8px 16px;
  padding-block: 12px;
}

.heading {
  display: grid;
  min-inline-size: 0;
  gap: 4px;
}

.title-row {
  display: flex;
  align-items: center;
}

.heading h2 {
  margin: 0;
  flex: 1;
  min-inline-size: 0;
  overflow-wrap: anywhere;

  @include type.text-heading(section);
}

.artist-hero .heading h2 {
  @include type.text-heading(title);
}

.title-row > button {
  min-inline-size: 48px;
  min-block-size: 48px;
}

.heading > span, .heading .artists {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.artists {
  display: flex;
  flex-wrap: wrap;
}

.artists button {
  color: var(--color-accent);
  border: 0;
  background: transparent;
  padding: 2px 6px 2px 0;
  min-block-size: 24px;

  @include type.text-style(action);
  @include type.text-weight(bold);
}

.actions {
  @include browse.collection-buttons;
}

.artist-hero .actions > button:last-child {
  flex: 1 1 auto;
  padding-inline: 8px;
}

.tabs {
  display: flex;
  margin-inline: 5px;
  border-block-end: 1px solid var(--glass-border);
}

.tabs button {
  flex: 1 1 0;
  min-inline-size: 0;
  min-block-size: 48px;
  border: 0;
  background: transparent;
  padding: 0 2px;
  color: var(--color-text-secondary);
  border-block-end: 2px solid transparent;

  @include type.text-style(action);
  @include type.text-weight(bold);
}

.tabs button[aria-pressed='true'] {
  color: var(--color-text-primary);
  border-block-end-color: var(--color-accent);
}

.grid {
  display: grid;
  grid-template-columns: repeat(2,minmax(0,1fr));
  gap: 18px 22px;
  padding: 8px 11px 12px;
}

.release-card {
  position: relative;
  min-inline-size: 0;
}

.card {
  @include browse.card;

  inline-size: 100%;
}

.card-play {
  position: absolute;
  inset-inline-end: 6px;
  inset-block-end: 55px;
  color: var(--color-text-primary);
  background: var(--color-elevated);
  border-radius: 50%;
  min-block-size: 42px;
  min-inline-size: 42px;
}

.panel {
  @include browse.panel(6px);

  display: grid;
  gap: 6px;
}

.list-heading {
  margin: 6px 11px 0;
  min-block-size: 30px;

  @include type.text-heading(section);
}

.filters {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  margin-inline: 5px;
}

.filters > button {
  min-block-size: 48px;
  border-radius: var(--radius-pill);
  padding-inline: 12px;
}

.filters > button[data-ui-icon-button] {
  min-inline-size: 48px;
  padding: 0;
  border: 1px solid var(--glass-border);
  background: var(--color-field);
}

.filters > button + button {
  margin-inline-start: 4px;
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

@media (width <= 345px) {
  .hero:not(.artist-hero) {
    grid-template-columns: minmax(0,104px) minmax(0,1fr);
    gap: 12px;
  }

  .artist-hero .heading h2 {
    @include type.text-heading(section);
  }

  .actions > button:first-child {
    padding-inline: 10px;
  }
}
</style>
