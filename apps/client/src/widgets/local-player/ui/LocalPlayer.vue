<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack } from '../../../shared/platform'
import type { PlaybackController } from '../model/usePlaybackController'
import type { WorkspaceDownloads } from '../model/useWorkspaceDownloads'
import { Heart, ListMusic, MicVocal, Music2, Volume2 } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { downloadDiscoveryId, TrackMenuButton, useTrackMenu } from '../../../entities/playback-queue'
import { RemoveDownloadDialog, TrackDownloadButton } from '../../../features/manage-downloads'
import { notify, UiIconButton } from '../../../shared/ui'
import { formatPlaybackTime } from '../model/formatPlaybackTime'
import PlayerPresentation from './PlayerPresentation.vue'
import PlayerTransport from './PlayerTransport.vue'

const props = defineProps<{ controller: PlaybackController; downloads: WorkspaceDownloads; panel: 'queue' | 'lyrics' | null; likeState: (track: CatalogTrack) => CatalogTrack['like']; likeSaving: boolean; likeError?: keyof Messages }>()
const emit = defineEmits<{ togglePanel: [panel: 'queue' | 'lyrics']; toggleLike: [recording: CatalogTrack] }>()
const expanded = defineModel<boolean>('expanded', { required: true })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const {
  supported, snapshot, volume: playerVolume, busy, phase, playbackStatus, currentRecording, activeTrackKey, artwork, artistLabel,
  currentMenuTarget, actions, lyricsWorkspace, radioActive, radioCanNext, shuffle, repeat, nextItem, previousItem,
  apply, seekLyrics, previousTrack, nextTrack, toggleShuffle, cycleRepeat,
} = props.controller
const volume = playerVolume.value
const { removing, removalTarget, confirmRemove, confirmUpgrade, queuedCurrent, downloading, playerDownload } = props.downloads
const openTrackMenu = useTrackMenu()
const seekPreview = ref<number>()
watch([activeTrackKey, phase], () => { seekPreview.value = undefined }, { flush: 'sync' })
watch(() => props.likeError, (key) => {
  if (key) notify.error(t(key))
})
const currentLike = computed(() => currentRecording.value ? props.likeState(currentRecording.value) : undefined)
const canLike = computed(() => Boolean(currentLike.value || actions.source.value))
const canDownload = computed(() => Boolean(actions.id.value || actions.source.value))
const liked = computed(() => Boolean(currentLike.value?.active || actions.likedPending.value))
const { text: lyricsText, loading: lyricsLoading, error: lyricsError } = lyricsWorkspace
watch([lyricsText, lyricsLoading, lyricsError, () => props.panel, phase], ([text, loading, error, panel, preparing]) => {
  if (panel === 'lyrics' && !preparing && !loading && !text?.lines.length && !error) emit('togglePanel', 'lyrics')
})

async function playerLike() {
  if (currentRecording.value && currentLike.value) {
    emit('toggleLike', currentRecording.value)
    return
  }
  try {
    await actions.submit('like')
  } catch {
    notify.error(t('likeSaveFailed'))
  }
}

function changePosition(event: Event) {
  const control = event.target as HTMLInputElement
  void apply({ kind: 'seek', position_ms: control.valueAsNumber }).finally(() => { seekPreview.value = undefined })
}

function previewPosition(event: Event) {
  seekPreview.value = (event.target as HTMLInputElement).valueAsNumber
}

function changeVolume(event: Event, immediate = false) {
  const control = event.target as HTMLInputElement
  playerVolume.set(control.valueAsNumber / 100, immediate)
}
</script>

<template>
  <footer v-if="supported" id="local-player" :class="$style['local-player']" :aria-label="t('audioPlayer')">
    <PlayerPresentation
      v-model:expanded="expanded" :title="snapshot?.title" :artwork="artwork" :show-lyrics="panel === 'lyrics'"
      :lyrics-workspace="lyricsWorkspace" @seek="seekLyrics" @artwork-error="artwork = null"
    >
      <template #track>
        <button v-if="!expanded" id="player-artwork" type="button" :class="$style.artwork" :disabled="!snapshot?.title" :aria-label="t('audioExpandPlayer')" :title="t('audioExpandPlayer')" @click="expanded = true">
          <img v-if="artwork" :src="artwork" alt="" @error="artwork = null">
          <Music2 v-else :size="20" aria-hidden="true" />
        </button>
        <div :class="[$style.track, { [$style['expanded-track']]: expanded }]">
          <strong :title="snapshot?.title ?? t('audioNothingPlaying')">{{ snapshot?.title ?? t('audioNothingPlaying') }}</strong>
          <button v-if="artistLabel && currentMenuTarget && openTrackMenu && (currentRecording || actions.entry.value?.kind === 'discovery' || downloadDiscoveryId(actions.saved.value) || actions.saved.value?.discovery_artist_id)" type="button" :class="$style.artist" :title="artistLabel" @click="openTrackMenu(currentMenuTarget, 'artists')">
            {{ artistLabel }}
          </button>
          <span v-else-if="artistLabel" :title="artistLabel">{{ artistLabel }}</span>
          <span v-if="playbackStatus && snapshot?.title" :title="t(playbackStatus)" role="status">{{ t(playbackStatus) }}</span>
        </div>
      </template>
      <template #like>
        <UiIconButton
          v-if="snapshot?.title && canLike" id="player-like" compact :label="t('trackLike', { title: snapshot.title })"
          :pressed="liked" :disabled="busy || Boolean(phase) || likeSaving || currentLike?.conflict || Boolean(actions.submitting.value) || actions.likedPending.value" :class="$style.like"
          @click="playerLike"
        >
          <Heart :size="18" aria-hidden="true" />
        </UiIconButton>
      </template>
      <template #menu>
        <TrackMenuButton v-if="currentMenuTarget" :target="currentMenuTarget" />
      </template>
      <template #transport>
        <PlayerTransport
          :playing="snapshot?.state === 'playing'" :busy="busy" :can-play="Boolean(!phase && snapshot?.title && snapshot.state !== 'error' && snapshot.state !== 'loading')"
          :can-next="radioActive ? radioCanNext : Boolean(nextItem)" :can-previous="Boolean(previousItem || (snapshot?.can_seek && snapshot.position_ms > 3000))"
          :radio="radioActive"
          :shuffle="shuffle" :repeat="repeat" @toggle-play="apply({ kind: snapshot?.state === 'playing' ? 'pause' : 'play' })"
          @previous="previousTrack" @next="nextTrack" @toggle-shuffle="toggleShuffle" @cycle-repeat="cycleRepeat"
        />
      </template>
      <template #progress>
        <span :class="$style.time">{{ formatPlaybackTime(seekPreview ?? snapshot?.position_ms ?? 0) }}</span>
        <input
          id="audio-position" :class="$style.position" :style="{ '--range-fill': `${Math.min(100, 100 * (seekPreview ?? snapshot?.position_ms ?? 0) / Math.max(1, snapshot?.duration_ms ?? 0))}%` }" type="range" min="0" :max="snapshot?.duration_ms ?? 0"
          :value="seekPreview ?? snapshot?.position_ms ?? 0" :disabled="busy || !snapshot?.can_seek" :aria-label="t('audioPosition')"
          :aria-busy="snapshot?.state === 'loading' || undefined"
          @input="previewPosition" @change="changePosition" @pointercancel="seekPreview = undefined"
        >
        <span :class="$style.time">{{ snapshot?.duration_ms == null ? '—' : formatPlaybackTime(snapshot.duration_ms) }}</span>
      </template>
      <template #download>
        <TrackDownloadButton
          v-if="snapshot?.title && canDownload" id="player-download" compact :title="snapshot.title" :downloaded="actions.downloaded.value"
          :downloading="Boolean(actions.downloading.value || queuedCurrent)" :disabled="removing || Boolean(actions.submitting.value) || (!currentRecording && (busy || Boolean(phase)))"
          :manage-disabled="removing" @download="playerDownload"
        />
      </template>
      <template #actions>
        <UiIconButton v-if="lyricsText?.lines.length" id="toggle-lyrics" compact :label="t('lyricsPanel')" :pressed="panel === 'lyrics'" :aria-expanded="panel === 'lyrics'" aria-controls="lyrics-panel" @click="$emit('togglePanel', 'lyrics')">
          <MicVocal :size="17" aria-hidden="true" />
        </UiIconButton>
        <UiIconButton v-if="!expanded" id="toggle-playback-panel" compact :label="t('playbackPanel')" :pressed="panel === 'queue'" :aria-expanded="panel === 'queue'" aria-controls="playback-panel" @click="$emit('togglePanel', 'queue')">
          <ListMusic :size="18" aria-hidden="true" />
        </UiIconButton>
        <div v-if="snapshot?.title" :class="$style.volume">
          <Volume2 :size="17" aria-hidden="true" />
          <input
            id="audio-volume" type="range" min="0" max="100" :style="{ '--range-fill': `${Math.round(volume * 100)}%` }" :value="Math.round(volume * 100)"
            :aria-label="t('audioVolume')" @input="changeVolume" @change="changeVolume($event, true)" @pointercancel="playerVolume.flush()" @lostpointercapture="playerVolume.flush()"
          >
        </div>
      </template>
    </PlayerPresentation>
    <RemoveDownloadDialog
      v-if="removalTarget" :title="removalTarget.title" :busy="removing" :operation-busy="busy || downloading"
      @keep="removalTarget = undefined" @remove="confirmRemove" @upgrade="confirmUpgrade"
    />
  </footer>
</template>

<style module lang="scss" src="./LocalPlayer.module.scss" />
