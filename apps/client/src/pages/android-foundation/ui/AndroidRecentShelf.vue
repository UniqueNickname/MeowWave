<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidHistory, AndroidTrack } from '../../../shared/platform'
import { ChevronRight } from '@lucide/vue'
import { onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount, androidBrowse, androidPersonal } from '../../../shared/platform'
import { UiIconButton } from '../../../shared/ui'
import AndroidMobileCover from './AndroidMobileCover.vue'

const props = defineProps<{ offline?: boolean, frequent?: boolean }>()
const emit = defineEmits<{ history: [], track: [row: AndroidTrack], playlist: [id: string, title: string], artist: [id: string, name: string], release: [id: string, title: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
type Card = { kind: 'recording', id: string, title: string, subtitle: string, track: AndroidTrack } | { kind: 'artist' | 'release' | 'playlist', id: string, title: string, subtitle: string, cover?: string }
const cards = ref<Card[]>([])
let generation = 0

async function trackCard(id: string): Promise<Card | undefined> {
  const result = await androidAccount.recording(id)
  const track = result.recording as AndroidTrack | null
  return track?.title ? { kind:'recording', id, title:track.title, subtitle:track.artists?.map(row=>row.name).join(', ') || '', track } : undefined
}

async function historyCard(row: AndroidHistory): Promise<Card | undefined> {
  const context = row.context
  if (context?.id) {
    try {
      if (context.kind === 'playlist') {
        const {playlist} = await androidAccount.playlistRead(context.id,0,1)
        if (typeof playlist?.title === 'string') return { kind:'playlist', id:context.id, title:playlist.title, subtitle:t('androidMobile.playlist'), cover:typeof playlist.cover_recording_id === 'string' ? playlist.cover_recording_id : row.recording_id }
      }
      if (context.kind === 'album') {
        const release = await androidBrowse.release(context.id)
        if (release.title) return { kind:'release', id:release.id, title:release.title, subtitle:release.artists.map(artist=>artist.name).join(', ') }
      }
      if (context.kind === 'artist') {
        const artist = await androidBrowse.artist(context.id)
        if (artist.name) return { kind:'artist', id:artist.id, title:artist.name, subtitle:t('androidMobile.artist') }
      }
    } catch { /* Missing context metadata can still show the actual recording. */ }
  }
  return trackCard(row.recording_id)
}

async function load() {
  const token = ++generation
  cards.value = []
  try {
    const rows = props.frequent
      ? (await androidPersonal.stats('recording',30,null,props.offline)).items.map(row=>({ id:row.key, get:()=>trackCard(row.key) }))
      : (await androidPersonal.history(null,props.offline)).items.map(row=>({ id:row.context?.id && ['playlist','album','artist'].includes(row.context.kind) ? `${row.context.kind}:${row.context.id}` : row.recording_id, get:()=>historyCard(row) }))
    const seen = new Set<string>()
    const selected = rows.filter(row => { if(seen.has(row.id)) return false;seen.add(row.id);return true }).slice(0,8)
    const result = await Promise.all(selected.map(row=>row.get().catch(()=>undefined)))
    if (token === generation) cards.value = result.filter((row): row is Card=>Boolean(row))
  } catch { /* A missing cached history must not block other home shelves. */ }
}
function open(card:Card) {
  if(card.kind==='recording')emit('track',card.track)
  else if(card.kind==='playlist')emit('playlist',card.id,card.title)
  else if(card.kind==='artist')emit('artist',card.id,card.title)
  else emit('release',card.id,card.title)
}

watch(()=>[props.offline,props.frequent],()=>{void load()},{immediate:true})
onUnmounted(()=>{generation++})
</script>

<template>
  <section v-if="cards.length" :class="$style.shelf">
    <div :class="$style.heading">
      <h2>{{ t(frequent ? 'androidPersonal.frequent' : 'androidPersonal.recent') }}</h2>
      <UiIconButton :label="t('androidPersonal.history')" @click="$emit('history')">
        <ChevronRight />
      </UiIconButton>
    </div>
    <div :class="$style.rail">
      <button v-for="row in cards" :key="`${row.kind}:${row.id}`" type="button" :class="$style.card" @click="open(row)">
        <AndroidMobileCover :id="row.id" :kind="row.kind" :recording-id="row.kind === 'playlist' ? row.cover : undefined" />
        <strong>{{ row.title }}</strong>
        <span>{{ row.subtitle }}</span>
      </button>
    </div>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;
@use './mobile-browse' as browse;

.shelf {
  display: grid;
  gap: 4px;
  min-inline-size: 0;
}

.heading {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.heading h2 {
  margin: 0;

  @include type.text-heading(section);
}

.rail {
  @include browse.rail;
}

.card {
  @include browse.card;
}
</style>
