<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDownloadControl, AndroidTrack } from '../../../shared/platform'
import { Disc3, Download, Heart, ListEnd, ListMusic, ListStart, Play, Radio, RefreshCw, Trash2, UserRound, X } from '@lucide/vue'
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount } from '../../../shared/platform'
import { UiButton, UiIconButton, UiModal } from '../../../shared/ui'
import AndroidMobileCover from './AndroidMobileCover.vue'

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
  <UiModal size="sheet" @close="$emit('close')">
    <div :class="$style.sheet">
      <header :class="$style.header">
        <span :class="$style.cover"><AndroidMobileCover :id="track.id" kind="recording" /></span>
        <span :class="$style.text"><strong>{{ track.title }}</strong><span>{{ artistNames }}</span></span>
        <UiIconButton :label="t('devicePairCancel')" @click="$emit('close')">
          <X />
        </UiIconButton>
      </header>
      <p v-if="error" role="alert">
        {{ t('androidMobile.error') }}
      </p>
      <template v-if="removing">
        <p>{{ t('androidDownloads.removeConfirm') }}</p>
        <UiButton @click="download({action:'remove', recording_id:track.id}); $emit('close')">
          {{ t('androidDownloads.remove') }}
        </UiButton>
        <UiButton variant="ghost" @click="removing = false">
          {{ t('devicePairCancel') }}
        </UiButton>
      </template>
      <template v-else-if="choosing">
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
      </template>
      <template v-else>
        <button type="button" :class="$style.action" @click="$emit('play')">
          <Play :size="20" />{{ t('androidMobile.playTrack') }}
        </button>
        <button type="button" :class="$style.action" :disabled="busy || !likeKnown" @click="toggle">
          <Heart :fill="liked ? 'currentColor' : 'none'" :size="20" />{{ t(liked ? 'androidMobile.unlikeTrack' : 'androidMobile.likeTrack') }}
        </button>
        <button type="button" :class="$style.action" @click="$emit('insert','play_next')">
          <ListStart :size="20" />{{ t('androidMobile.playNext') }}
        </button>
        <button type="button" :class="$style.action" @click="$emit('radio',track)">
          <Radio :size="20" />{{ t('androidPersonal.openRadio') }}
        </button>
        <button type="button" :class="$style.action" @click="$emit('insert','append')">
          <ListEnd :size="20" />{{ t('androidMobile.appendQueue') }}
        </button>
        <button v-if="ready" type="button" :class="$style.action" @click="download({action:'upgrade',recording_id:track.id,allow_metered:false}); $emit('close')">
          <RefreshCw :size="20" />{{ t('androidDownloads.upgrade') }}
        </button>
        <button v-if="ready" type="button" :class="$style.action" @click="removing = true">
          <Trash2 :size="20" />{{ t('androidDownloads.remove') }}
        </button>
        <button v-else type="button" :class="$style.action" @click="download({action:'enqueue',recording_id:track.id,allow_metered:false}); $emit('close')">
          <Download :size="20" />{{ t('androidDownloads.download') }}
        </button>
        <button type="button" :class="$style.action" @click="list()">
          <ListMusic :size="20" />{{ t('androidMobile.addPlaylist') }}
        </button>
        <button v-if="track.metadata?.release_id" type="button" :class="$style.action" @click="$emit('release',track.metadata.release_id,track.metadata.album_title ?? t('androidMobile.album'))">
          <Disc3 :size="20" />{{ track.metadata.album_title ?? t('androidMobile.album') }}
        </button>
        <button v-for="artist in track.artists" :key="artist.id" type="button" :class="$style.action" @click="$emit('artist',artist.id,artist.name)">
          <UserRound :size="20" />{{ artist.name }}
        </button>
      </template>
    </div>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.sheet {
  display: grid;
  gap: var(--space-xs);
}

.header {
  display: flex;
  align-items: center;
  gap: 12px;
  padding-block-end: 8px;
  border-block-end: 1px solid var(--color-border);
}

.cover {
  flex: 0 0 48px;
}

.text {
  display: grid;
  flex: 1;
  min-inline-size: 0;
}

.text strong, .text span {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.text span {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.action {
  display: flex;
  align-items: center;
  gap: 14px;
  border: 0;
  background: transparent;
  color: inherit;
  padding: 8px;
  min-block-size: 48px;
  border-radius: var(--radius-control);

  @include type.text-inherit; @include type.text-align-start;
}

.action:hover {
  background: var(--color-hover);
}

.sheet h2 {
  margin: 8px 0;

  @include type.text-heading(section);
}

.sheet p {
  margin: 4px 0;
}
</style>
