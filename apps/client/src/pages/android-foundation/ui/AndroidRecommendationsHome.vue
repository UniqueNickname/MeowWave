<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidRecommendation, AndroidStation } from '../../../shared/platform'
import { ChevronRight, Play, Radio } from '@lucide/vue'
import { nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidPersonal } from '../../../shared/platform'
import { UiButton, UiIconButton } from '../../../shared/ui'
import AndroidMobileCover from './AndroidMobileCover.vue'

const props = defineProps<{ radioOnly?: boolean, offline?: boolean }>()
const emit = defineEmits<{ station: [station: AndroidStation, autoPlay?: boolean], collection: [collection: AndroidRecommendation, title: string], radio: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const stations = ref<AndroidStation[]>([])
const collections = ref<AndroidRecommendation[]>([])
const covers = ref<Record<string,string>>({})
const busy = ref(false)
const error = ref(false)
const stationNext = ref<string | null>(null)
const stationSentinel = ref<HTMLElement>()
const moreBusy = ref(false)
const moreError = ref(false)
let observer: IntersectionObserver | undefined
let generation = 0
const kinds = ['daily_mix', 'weekly_releases', 'acoustic', 'thematic', 'discovery', 'forgotten'] as const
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
        const recording = details?.items.find(item => item.recording_id)?.recording_id
        const release = details?.items.find(item => item.release_id)?.release_id
        if (token === generation && (recording || release)) covers.value = { ...covers.value, [row.id]: `${recording ? 'recording' : 'release'}:${recording ?? release}` }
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
    <section v-if="!radioOnly && collections.length" :class="$style.section">
      <h2>{{ t('androidPersonal.forYou') }}</h2>
      <div :class="$style.cards">
        <button v-for="row in collections" :key="row.id" type="button" :class="$style.card" @click="emit('collection',row,title(row))">
          <AndroidMobileCover v-if="covers[row.id]?.startsWith('release:')" :id="covers[row.id]?.slice(8)" kind="release" />
          <AndroidMobileCover v-else kind="playlist" :recording-id="covers[row.id]?.slice(10)" />
          <strong>{{ title(row) }}</strong>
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
    <section v-if="radioOnly || stations.length" :class="[$style.section,{[$style.panel]:radioOnly}]">
      <div :class="$style.heading">
        <h2>{{ t(radioOnly ? 'androidPersonal.yourStations' : 'androidPersonal.stations') }}</h2>
        <UiIconButton v-if="!radioOnly" :label="t('androidPersonal.stations')" @click="emit('radio')">
          <ChevronRight />
        </UiIconButton>
      </div>
      <div v-if="stations.length" :class="radioOnly ? $style.grid : $style.cards">
        <button v-for="station in stations" :key="station.id" type="button" :class="$style.card" @click="emit('station',station)">
          <AndroidMobileCover :id="station.seed_id" :kind="station.seed_kind" />
          <strong>{{ station.title || t('androidMobile.radio') }}</strong>
          <span>{{ t(station.seed_kind === 'artist' ? 'androidPersonal.artistRadio' : 'androidPersonal.trackRadio') }}</span>
        </button>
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

.shelves,.section {
  display:grid;
  gap:12px;
}

.heading {
  display:flex;
  align-items:center;
  justify-content:space-between;
}

.section h2 {
  margin:0;

  @include type.text-heading(section);
}

.panel {
  background:var(--fill-panel);
  border:1px solid var(--glass-border);
  border-radius:24px;
  padding:14px;
}

.cards {
  display:grid;
  grid-auto-flow:column;
  grid-auto-columns:minmax(0,44%);
  gap:12px;
  overflow-x:auto;
  scrollbar-width:none;
}

.grid {
  display:grid;
  grid-template-columns:repeat(2,minmax(0,1fr));
  gap:14px;
}

.card {
  min-inline-size:0;
  display:grid;
  gap:6px;
  border:0;
  background:transparent;
  color:inherit;
  padding:0;

  @include type.text-inherit; @include type.text-align-start;
}

.card strong,.card > span:last-child:not(:first-child) {
  overflow:hidden;
  text-overflow:ellipsis;
  white-space:nowrap;
}

.card > span:last-child:not(:first-child) {
  color:var(--color-text-secondary);

  @include type.text-style(secondary);
}

.empty {
  display:flex;
  gap:0;
  align-items:center;
  color:var(--color-text-secondary);
}

.feature {
  display:flex;
  align-items:center;
  gap:0;
  padding:14px;
  border:1px solid var(--glass-border);
  border-radius:24px;
  background:var(--fill-panel);
}

.feature-link {
  display:flex;
  align-items:center;
  flex:1;
  gap:0;
  min-inline-size:0;
  background:transparent;
  border:0;
  color:inherit;
  padding:0;

  @include type.text-inherit;
  @include type.text-align-start;
}

.feature-cover {
  flex:0 0 94px;
}

.feature-text {
  display:grid;
  gap:6px;
  min-inline-size:0;
}

.feature-text span {
  color:var(--color-text-secondary);

  @include type.text-style(secondary);
}

.sentinel {
  block-size: 1px;
}

.empty > * + * {
  margin-inline-start: 8px;
}

.feature > * + * {
  margin-inline-start: 8px;
}

.feature-link > * + * {
  margin-inline-start: 12px;
}
</style>
