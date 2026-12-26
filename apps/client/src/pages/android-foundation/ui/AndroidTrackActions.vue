<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDownloadControl, AndroidTrack } from '../../../shared/platform'
import { Disc3, Download, Heart, ListEnd, ListStart, Play, Plus, Radio, RefreshCw, Trash2, UserRound } from '@lucide/vue'
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'
import AndroidMobileActionSheet from './AndroidMobileActionSheet.vue'

const props = defineProps<{ track: AndroidTrack, ready?: boolean, download: (value: AndroidDownloadControl) => Promise<void> }>()
const emit = defineEmits<{ close: [], play: [], radio: [track: AndroidTrack], insert: [action: 'play_next' | 'append'], artist: [id: string, name: string], release: [id: string, title: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const busy = ref(false)
const error = ref(false)
const liked = ref(false)
const likeKnown = ref(false)
const choosing = ref(false)
const removing = ref(false)
const playlists = ref<Array<{ id: string, title: string }>>([])
const next = ref<number | null>(null)
const linkedArtists = computed(() => props.track.artists?.filter(person => Boolean(person.id)) ?? [])
const artistNames = computed(() => props.track.artists?.map(person => person.name).join(', ') ?? '')
async function toggle() {
  busy.value = true
  error.value = false
  try { liked.value = (await androidAccount.setLike(props.track.id,!liked.value)).active }
  catch { error.value = true }
  finally { busy.value = false }
}
async function list(more = false) {
  choosing.value = true
  busy.value = true
  error.value = false
  try {
    const page = await androidAccount.playlistList(more ? next.value ?? 0 : 0,30)
    const rows = page.items.flatMap(row => typeof row.id === 'string' && typeof row.title === 'string' ? [{ id: row.id, title: row.title }] : [])
    playlists.value = more ? [...playlists.value,...rows] : rows
    next.value = page.next_offset
  } catch { error.value = true }
  finally { busy.value = false }
}
async function append(id: string) {
  busy.value = true
  error.value = false
  try {
    // Native playlist edit uses explicit item IDs. Resolve the last item
    // through bounded pages so append preserves the existing order.
    let offset = 0
    let tail: string | null = null
    while (true) {
      const page = await androidAccount.playlistRead(id, offset,100)
      if (!page.playlist || page.conflict) throw new Error('conflict')
      const last = page.items.at(-1)?.id
      if (typeof last === 'string') tail = last
      if (page.next_offset === null) break
      if (page.next_offset <= offset || page.next_offset > 25000) throw new Error('invalid page')
      offset = page.next_offset
    }
    const result = await androidAccount.playlistMutate(id,{action:'insert',recording_id:props.track.id,after_item_id:tail})
    if (result.conflict) throw new Error('conflict')
    emit('close')
  } catch { error.value = true }
  finally { busy.value = false }
}
onMounted(async () => {
  try { liked.value = (await androidAccount.likeState(props.track.id)).active; likeKnown.value = true }
  catch { error.value = true }
})
</script>

<template>
  <AndroidMobileActionSheet :id="track.id" kind="recording" :title="track.title" :subtitle="artistNames" @close="$emit('close')">
    <p v-if="error" role="alert" :class="$style.error">
      {{ t('androidMobile.error') }}
    </p>
    <div v-if="removing" :class="$style.confirmation">
      <p>{{ t('androidDownloads.removeConfirm') }}</p>
      <UiButton @click="download({action:'remove', recording_id:track.id}); $emit('close')">
        {{ t('androidDownloads.remove') }}
      </UiButton>
      <UiButton variant="ghost" @click="removing = false">
        {{ t('devicePairCancel') }}
      </UiButton>
    </div>
    <div v-else-if="choosing" :class="$style.confirmation">
      <h2>{{ t('androidMobile.choosePlaylist') }}</h2>
      <p v-if="!busy && !playlists.length">
        {{ t('androidMobile.noPlaylists') }}
      </p>
      <UiButton v-for="playlist in playlists" :key="playlist.id" :disabled="busy" @click="append(playlist.id)">
        {{ playlist.title }}
      </UiButton>
      <UiButton v-if="next !== null" :disabled="busy" @click="list(true)">
        {{ t('androidDownloads.more') }}
      </UiButton>
      <UiButton variant="ghost" @click="choosing = false">
        {{ t('androidMobile.back') }}
      </UiButton>
    </div>
    <template v-else>
      <div data-mobile-sheet-group>
        <button type="button" data-mobile-sheet-action @click="$emit('insert','play_next')">
          <ListStart :size="20" />{{ t('androidMobile.playNext') }}
        </button>
        <button type="button" data-mobile-sheet-action @click="$emit('insert','append')">
          <ListEnd :size="20" />{{ t('androidMobile.appendQueue') }}
        </button>
        <button type="button" data-mobile-sheet-action @click="list()">
          <Plus :size="20" />{{ t('androidMobile.addPlaylist') }}
        </button>
      </div>
      <div data-mobile-sheet-group>
        <button type="button" data-mobile-sheet-action @click="$emit('play')">
          <Play :size="20" />{{ t('androidMobile.playTrack') }}
        </button>
        <button type="button" data-mobile-sheet-action :disabled="busy || !likeKnown" @click="toggle">
          <Heart :fill="liked ? 'currentColor' : 'none'" :size="20" />{{ t(liked ? 'androidMobile.unlikeTrack' : 'androidMobile.likeTrack') }}
        </button>
        <button type="button" data-mobile-sheet-action @click="$emit('radio',track)">
          <Radio :size="20" />{{ t('androidPersonal.openRadio') }}
        </button>
        <button v-if="ready" type="button" data-mobile-sheet-action @click="download({action:'upgrade',recording_id:track.id,allow_metered:false}); $emit('close')">
          <RefreshCw :size="20" />{{ t('androidDownloads.upgrade') }}
        </button>
        <button v-else type="button" data-mobile-sheet-action @click="download({action:'enqueue',recording_id:track.id,allow_metered:false}); $emit('close')">
          <Download :size="20" />{{ t('androidDownloads.download') }}
        </button>
      </div>
      <div v-if="track.metadata?.release_id || linkedArtists.length" data-mobile-sheet-group>
        <button v-if="track.metadata?.release_id" type="button" data-mobile-sheet-action @click="$emit('release',track.metadata.release_id,track.metadata.album_title ?? t('androidMobile.album'))">
          <Disc3 :size="20" />{{ track.metadata.album_title ?? t('androidMobile.album') }}
        </button>
        <button v-for="artist in linkedArtists" :key="artist.id" type="button" data-mobile-sheet-action @click="$emit('artist',artist.id,artist.name)">
          <UserRound :size="20" />{{ artist.name }}
        </button>
      </div>
      <div v-if="ready" data-mobile-sheet-group>
        <button type="button" data-mobile-sheet-action data-danger @click="removing = true">
          <Trash2 :size="20" />{{ t('androidDownloads.remove') }}
        </button>
      </div>
    </template>
  </AndroidMobileActionSheet>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.confirmation {
  display: grid;
  gap: var(--space-xs);
  padding-block-start: 8px;
}

.confirmation p, .error {
  margin: 4px 0;
  overflow-wrap: anywhere;
}

.confirmation h2 {
  margin: 8px 0;

  @include type.text-heading(section);
}

.error {
  color: var(--color-negative);
}
</style>
