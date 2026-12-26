<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidRecommendation, AndroidRecommendationItem, AndroidStation } from '../../../shared/platform'
import { ChevronRight, Play, Radio } from '@lucide/vue'
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidPersonal } from '../../../shared/platform'
import { UiButton, UiIconButton } from '../../../shared/ui'
import AndroidMobileCover from './AndroidMobileCover.vue'

const props = defineProps<{ radioOnly?: boolean, offline?: boolean, category?: 'overview' | 'radio' | 'newReleases' | 'playlists' }>()
const emit = defineEmits<{ station: [station: AndroidStation, autoPlay?: boolean], collection: [collection: AndroidRecommendation, title: string], radio: [], release: [id: string, title: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const stations = ref<AndroidStation[]>([])
const collections = ref<AndroidRecommendation[]>([])
const covers = ref<Record<string,string[]>>({})
const detailsByCollection = ref<Record<string,{items: AndroidRecommendationItem[], complete: boolean}>>({})
const busy = ref(false)
const error = ref(false)
const stationNext = ref<string | null>(null)
const stationSentinel = ref<HTMLElement>()
const moreBusy = ref(false)
const moreError = ref(false)
let observer: IntersectionObserver | undefined
let generation = 0
const kinds = ['daily_mix', 'weekly_releases', 'acoustic', 'thematic', 'discovery', 'forgotten'] as const
const visibleCollections = computed(() => collections.value.filter(row => props.category === 'newReleases' ? row.kind === 'weekly_releases' || row.kind === 'acoustic' : props.category === 'playlists' ? row.kind !== 'weekly_releases' : props.category !== 'radio'))
const weeklyReleases = computed(() => collections.value.filter(row=>row.kind==='weekly_releases').flatMap(row => detailsByCollection.value[row.id]?.items.flatMap(item=>item.release?.id ? [item.release] : []) ?? []))
function countLabel(row: AndroidRecommendation) {
  const details = detailsByCollection.value[row.id]
  if (!details?.complete) return ''
  return t(row.kind === 'weekly_releases' ? 'androidMobile.releaseCount' : 'androidPersonal.trackCount',{count:details.items.length})
}
const showStations = computed(() => props.radioOnly || props.category === 'overview' || props.category === 'radio' || !props.category)
function title(collection: AndroidRecommendation) { return t(`androidPersonal.${collection.kind}`) }
async function load() {
  const token = ++generation
  busy.value = true
  error.value = false
  stationNext.value = null
  moreBusy.value = false
  moreError.value = false
  async function stationsPage(cacheOnly: boolean) {
    try {
      const page = await androidPersonal.stations(null, cacheOnly)
      if (token === generation) {
        stations.value = page.items
        stationNext.value = page.next_cursor ?? null
      }
      return true
    } catch { return false }
  }
  async function collectionPage(kind: AndroidRecommendation['kind'], cacheOnly: boolean) {
    try {
      const page = await androidPersonal.collections(kind, null, cacheOnly)
      const selected = page.items.filter(row => row.state !== 'stale').slice(0, kind === 'acoustic' || kind === 'thematic' ? 5 : 1)
      if (token !== generation) return false
      collections.value = [...collections.value.filter(row => row.kind !== kind), ...selected].sort((a,b) => kinds.indexOf(a.kind)-kinds.indexOf(b.kind))
      for (const row of selected) {
        const details = await androidPersonal.items(row.id,null,cacheOnly).catch(() => undefined)
        if (token === generation && details) detailsByCollection.value = { ...detailsByCollection.value, [row.id]:{items:details.items, complete:!details.has_more} }
        const artwork = [...new Set((details?.items ?? []).flatMap(item => item.recording_id ? [`recording:${item.recording_id}`] : item.release_id ? [`release:${item.release_id}`] : []))].slice(0,3)
        if (token === generation && artwork.length) covers.value = { ...covers.value, [row.id]: artwork }
      }
      return true
    } catch { return false }
  }
  const calls = [stationsPage,...(!props.radioOnly ? kinds.map(kind => (cacheOnly:boolean) => collectionPage(kind,cacheOnly)) : [])]
  const results = await Promise.all(calls.map(fn=>fn(true)))
  // The account transport serializes native operations. Do not enqueue seven
  // network requests ahead of playback or account sync, especially offline.
  if (!props.offline) for (const [index,fn] of calls.entries()) {
    if (token !== generation) return
    results[index] = await fn(false) || results[index] === true
  }
  if (token === generation) {
    busy.value = false
    error.value = !results.some(Boolean)
    if (props.radioOnly && stationNext.value) void nextTick(() => {
      const box = stationSentinel.value?.getBoundingClientRect()
      if (box && box.top < window.innerHeight + 120 && box.bottom >= 0) void moreStations()
    })
  }
}
async function moreStations() {
  const cursor = stationNext.value
  if (!props.radioOnly || busy.value || moreBusy.value || !cursor) return
  const token = generation
  moreBusy.value = true
  moreError.value = false
  try {
    const page = await androidPersonal.stations(cursor, props.offline)
    if (token !== generation) return
    const seen = new Set(stations.value.map(row => row.id))
    const added = page.items.filter(row => { if (seen.has(row.id)) return false; seen.add(row.id); return true })
    stations.value = [...stations.value, ...added]
    stationNext.value = page.next_cursor && page.next_cursor !== cursor ? page.next_cursor : null
  } catch { if (token === generation) moreError.value = true }
  finally {
    if (token === generation) {
      moreBusy.value = false
      if (!moreError.value && stationNext.value) void nextTick(() => {
        const box = stationSentinel.value?.getBoundingClientRect()
        if (box && box.top < window.innerHeight + 120 && box.bottom >= 0) void moreStations()
      })
    }
  }
}
watch(stationSentinel, (current, previous) => {
  if (previous) observer?.unobserve(previous)
  if (current) observer?.observe(current)
})
onMounted(() => {
  observer = new IntersectionObserver(records => { if (records.some(row => row.isIntersecting)) void moreStations() }, { rootMargin: '120px' })
  void load()
})
watch(() => props.offline, () => { void load() })
onUnmounted(() => { observer?.disconnect(); generation++ })
</script>

<template>
  <div :class="$style.shelves">
    <section v-if="category === 'newReleases' && weeklyReleases.length" :class="$style.section">
      <h2>{{ t('androidPersonal.weekly_releases') }}</h2>
      <div :class="$style.cards">
        <button v-for="row in weeklyReleases" :key="row.id" type="button" :class="$style.card" @click="emit('release',row.id,row.title)">
          <AndroidMobileCover :id="row.id" kind="release" />
          <strong>{{ row.title }}</strong>
          <span>{{ row.artists?.map(artist => artist.name).join(', ') }}</span>
        </button>
      </div>
    </section>
    <section v-if="!radioOnly && visibleCollections.length" :class="$style.section">
      <h2>{{ t(category === 'newReleases' ? 'androidPersonal.newReleases' : 'androidPersonal.forYou') }}</h2>
      <div :class="$style.cards">
        <button v-for="row in visibleCollections" :key="row.id" type="button" :class="$style.card" @click="emit('collection',row,title(row))">
          <span :class="[$style.stack,{[$style.layered]:(covers[row.id]?.length ?? 0) > 1}]">
            <AndroidMobileCover v-for="cover in covers[row.id] ?? ['playlist:']" :id="cover.startsWith('release:') ? cover.slice(8) : cover.slice(10)" :key="cover" :kind="cover.startsWith('release:') ? 'release' : cover.startsWith('recording:') ? 'recording' : 'playlist'" />
          </span>
          <strong>{{ title(row) }}</strong>
          <span v-if="countLabel(row)">{{ countLabel(row) }}</span>
        </button>
      </div>
    </section>
    <section v-if="radioOnly && stations[0]" :class="$style.feature">
      <button type="button" :class="$style['feature-link']" @click="emit('station',stations[0])">
        <span :class="$style['feature-cover']"><AndroidMobileCover :id="stations[0].seed_id" :kind="stations[0].seed_kind" /></span>
        <span :class="$style['feature-text']"><strong>{{ stations[0].title || t('androidMobile.radio') }}</strong><span>{{ t(stations[0].seed_kind === 'artist' ? 'androidPersonal.artistRadio' : 'androidPersonal.trackRadio') }}</span></span>
      </button>
      <UiIconButton :label="t('androidPlayer.play')" @click="emit('station',stations[0],true)">
        <Play />
      </UiIconButton>
    </section>
    <section v-if="showStations && (radioOnly || stations.length)" :class="[$style.section,{[$style.panel]:radioOnly}]">
      <div :class="$style.heading">
        <h2>{{ t(radioOnly ? 'androidPersonal.yourStations' : 'androidPersonal.stations') }}</h2>
        <UiIconButton v-if="!radioOnly" :label="t('androidPersonal.stations')" @click="emit('radio')">
          <ChevronRight />
        </UiIconButton>
      </div>
      <div v-if="stations.length" :class="radioOnly ? $style.grid : $style.cards">
        <article v-for="station in stations" :key="station.id" :class="$style['station-card']">
          <button type="button" :class="$style.card" @click="emit('station',station)">
            <AndroidMobileCover :id="station.seed_id" :kind="station.seed_kind" />
            <strong>{{ station.title || t('androidMobile.radio') }}</strong>
            <span>{{ t(station.seed_kind === 'artist' ? 'androidPersonal.artistRadio' : 'androidPersonal.trackRadio') }}</span>
          </button>
          <UiIconButton v-if="radioOnly" :class="$style['station-play']" :label="t('androidPlayer.play')" @click="emit('station',station,true)">
            <Play :size="17" fill="currentColor" />
          </UiIconButton>
        </article>
      </div>
      <div v-if="radioOnly && stationNext" ref="stationSentinel" :class="$style.sentinel" aria-hidden="true" />
      <p v-if="radioOnly && moreError" role="alert">
        {{ t('androidPersonal.unavailable') }} <UiButton @click="moreStations">
          {{ t('authRetry') }}
        </UiButton>
      </p>
      <p v-else-if="!stations.length && !busy && !error" :class="$style.empty">
        <Radio />{{ t('androidPersonal.noStations') }}
      </p>
    </section>
    <p v-if="busy && !collections.length && !stations.length" role="status">
      {{ t('androidMobile.loading') }}
    </p>
    <p v-if="error" role="alert">
      {{ t('androidPersonal.unavailable') }} <UiButton @click="load">
        {{ t('authRetry') }}
      </UiButton>
    </p>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;
@use './mobile-browse' as browse;

.shelves, .section {
  display: grid;
  gap: 12px;
  min-inline-size: 0;
}

.heading {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.section h2 {
  margin: 0;

  @include type.text-heading(section);
}

.panel {
  @include browse.panel(18px);
}

.cards {
  @include browse.rail;
}

.grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 20px;
}

.card {
  @include browse.card;

  inline-size: 100%;
}

.station-card {
  position: relative;
  min-inline-size: 0;
}

.station-play {
  position: absolute;
  inset-inline-end: 6px;
  inset-block-end: 50px;
  min-inline-size: 48px;
  min-block-size: 48px;
  border-radius: 50%;
  color: var(--color-text-primary);
  background: var(--color-elevated);
}

.stack {
  display: grid;
  aspect-ratio: 1;
  position: relative;
  align-items: center;

  --mobile-cover-radius: 20px;
}

.layered {
  border-radius: 20px;
  background: var(--fill-panel);
}

.layered > span {
  position: absolute;
  inline-size: 62%;
  inset-inline-start: 4%;
  transform: rotate(-8deg);
}

.layered > span:nth-child(2) {
  inset-inline-start: 18%;
  transform: rotate(0);
}

.layered > span:nth-child(3) {
  inset-inline-start: 32%;
  transform: rotate(8deg);
}

.empty {
  display: flex;
  align-items: center;
  color: var(--color-text-secondary);
}

.empty > svg {
  margin-inline-end: 8px;
}

.feature {
  @include browse.panel;

  display: flex;
  align-items: flex-end;
  position: relative;
  min-block-size: 152px;
}

.feature-link {
  display: flex;
  align-items: flex-start;
  align-self: stretch;
  flex: 1;
  min-inline-size: 0;
  background: transparent;
  border: 0;
  color: inherit;
  padding: 0;

  @include type.text-inherit;
  @include type.text-align-start;
}

.feature-cover {
  flex: 0 0 94px;
  margin-inline-end: 14px;
}

.feature-text {
  display: grid;
  gap: 6px;
  min-inline-size: 0;
  padding-block-end: 48px;
}

.feature-text strong {
  @include type.text-heading(section);
}

.feature-text span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.feature > button:last-child {
  position: absolute;
  inset-inline-end: 14px;
  inset-block-end: 14px;
  min-inline-size: 48px;
  min-block-size: 48px;
  border-radius: 50%;
  background: var(--fill-accent);
  color: var(--color-on-accent);
}

.sentinel {
  block-size: 1px;
}
</style>
