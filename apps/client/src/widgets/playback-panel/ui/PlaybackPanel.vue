<script setup lang="ts">
import type { ContextItem, PlaybackTrack, QueueItem, RecentPlayback } from '../../../entities/playback-queue'
import type { LyricsWorkspace } from '../../../features/lyrics'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, DownloadItem } from '../../../shared/platform'
import { Heart, History, ListMusic, X } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { PlaybackLikeButton, TrackMenuButton, trackMenuTarget, useVisibleDiscoveryCredits } from '../../../entities/playback-queue'
import { LyricsPanel } from '../../../features/lyrics'
import { TrackDownloadButton } from '../../../features/manage-downloads'
import { UiButton, UiIconButton, UiPanel, UiTrackList, UiTrackRow } from '../../../shared/ui'

const props = defineProps<{ mode: 'queue' | 'lyrics' | null; lyricsWorkspace?: LyricsWorkspace; items: QueueItem[]; recentItems: RecentPlayback[]; activeTrackKey?: string; contextItems: ContextItem[]; saveFailed: boolean; localAudio: boolean; audioBusy?: boolean; activeQueueId?: string; playing?: boolean; downloadedIds?: ReadonlySet<string>; downloadItems?: DownloadItem[]; pendingIds?: ReadonlySet<string>; downloadBusy?: boolean; likeState: (track: CatalogTrack) => CatalogTrack['like']; likeSaving?: boolean }>()
const emit = defineEmits<{ close: []; seek: [positionMs: number]; move: [id: string, direction: -1 | 1]; remove: [id: string]; openRecording: [id: string]; playItem: [id: string]; playContext: [item: ContextItem]; playRecent: [track: PlaybackTrack]; download: [recording: CatalogTrack]; like: [recording: CatalogTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const root = ref<HTMLElement>()
const active = defineModel<'queue' | 'recent'>({ required: true })
const discoveryTracks = computed(() => [...props.contextItems, ...props.recentItems].flatMap(item => item.track.kind === 'discovery' ? [item.track.track] : []))
const credits = useVisibleDiscoveryCredits(() => root.value, () => discoveryTracks.value)
</script>

<template>
  <aside :id="mode === 'lyrics' ? undefined : 'playback-panel'" ref="root" :class="[$style['playback-shell'], { [$style['lyrics-shell']]: mode === 'lyrics' }]" :aria-label="t(mode === 'lyrics' ? 'lyricsPanel' : 'playbackPanel')">
    <UiPanel v-if="mode === 'lyrics'" :class="$style['lyrics-content']">
      <div :class="$style.tabs">
        <UiIconButton compact :label="t('lyricsClose')" :class="$style.close" @click="$emit('close')">
          <X :size="18" aria-hidden="true" />
        </UiIconButton>
      </div>
      <LyricsPanel v-if="lyricsWorkspace" :workspace="lyricsWorkspace" @seek="$emit('seek', $event)" />
    </UiPanel>
    <UiPanel v-else :class="$style.playback">
      <div :class="$style.tabs">
        <UiButton id="queue-tab" variant="ghost" :aria-pressed="active === 'queue'" @click="active = 'queue'">
          {{ t('queue') }}
        </UiButton>
        <UiButton id="recent-tab" variant="ghost" :aria-pressed="active === 'recent'" @click="active = 'recent'">
          {{ t('recentlyPlayed') }}
        </UiButton>
        <UiIconButton compact :label="t('queueClose')" :class="$style.close" @click="$emit('close')">
          <X :size="18" aria-hidden="true" />
        </UiIconButton>
      </div>
      <template v-if="active === 'queue'">
        <p v-if="saveFailed" :class="$style.error" role="alert">
          {{ t('queueSaveFailed') }}
        </p>
        <template v-if="contextItems.length">
          <UiTrackList id="playback-context" compact :aria-label="t('queuePlaybackContext')">
            <li v-for="(item, index) in contextItems" :key="item.id">
              <CatalogRow
                v-if="item.track.kind === 'catalog'" compact :entry="{ kind: 'recording', recording: item.track.recording }" :download="downloadItems?.find(download => download.recording_id === (item.track.kind === 'catalog' ? item.track.recording.id : undefined))"
                :album="item.track.album" :discovery-artwork="item.track.discoveryArtwork"
                :disabled="audioBusy" :position="index + 1" :playing="playing" :active="activeQueueId === item.id"
                :play-label="localAudio ? t('trackPlay', { title: item.track.recording.title }) : undefined" @play="$emit('playContext', item)"
              >
                <template #actions>
                  <TrackDownloadButton
                    v-if="localAudio" row compact :title="item.track.recording.title" :recording-id="item.track.recording.id" :downloaded="downloadedIds?.has(item.track.recording.id)"
                    :downloading="pendingIds?.has(item.track.recording.id)" :disabled="downloadedIds?.has(item.track.recording.id) && (audioBusy || downloadBusy)"
                    @download="$emit('download', item.track.recording)"
                  />
                  <UiIconButton v-if="likeState(item.track.recording)" compact data-track-row-action="like" :label="t('trackLike', { title: item.track.recording.title })" :pressed="likeState(item.track.recording)?.active" :disabled="likeSaving || likeState(item.track.recording)?.conflict" @click="$emit('like', item.track.recording)">
                    <Heart :size="18" aria-hidden="true" :fill="likeState(item.track.recording)?.active ? 'currentColor' : 'none'" />
                  </UiIconButton>
                  <TrackMenuButton :target="trackMenuTarget(item.track)" />
                </template>
              </CatalogRow>
              <UiTrackRow
                v-else :title="item.track.track.title" compact
                :data-discovery-track="item.track.kind === 'discovery' ? item.track.track.id : undefined"
                :subtitle="item.track.kind === 'discovery' ? credits.label(item.track.track) : item.track.track.channel ?? undefined"
                :artwork="item.track.kind === 'discovery' ? item.track.artwork : undefined" :album="item.track.kind === 'discovery' ? item.track.track.album?.title : undefined"
                :position="index + 1" :playing="playing" :active="activeQueueId === item.id" :disabled="audioBusy"
                :play-label="localAudio ? t('trackPlay', { title: item.track.track.title }) : undefined" @play="$emit('playContext', item)"
              >
                <template #actions>
                  <PlaybackLikeButton :track="item.track" />
                  <TrackMenuButton :target="trackMenuTarget(item.track)" />
                </template>
              </UiTrackRow>
            </li>
          </UiTrackList>
          <h3 v-if="items.length">
            {{ t('queueManual') }}
          </h3>
        </template>
        <UiTrackList v-if="items.length" compact>
          <li v-for="(item, index) in items" :key="item.id">
            <CatalogRow
              compact :entry="{ kind: 'recording', recording: item.recording }" :download="downloadItems?.find(download => download.recording_id === item.recording.id)" :disabled="audioBusy" :position="index + 1" :playing="playing" :active="activeQueueId === item.id"
              :play-label="localAudio ? t('trackPlay', { title: item.recording.title }) : undefined" @play="$emit('playItem', item.id)"
            >
              <template #actions>
                <TrackDownloadButton
                  v-if="localAudio" row compact :title="item.recording.title" :recording-id="item.recording.id" :downloaded="downloadedIds?.has(item.recording.id)"
                  :downloading="pendingIds?.has(item.recording.id)" :disabled="downloadedIds?.has(item.recording.id) && (audioBusy || downloadBusy)"
                  @download="$emit('download', item.recording)"
                />
                <UiIconButton v-if="likeState(item.recording)" compact data-track-row-action="like" :label="t('trackLike', { title: item.recording.title })" :pressed="likeState(item.recording)?.active" :disabled="likeSaving || likeState(item.recording)?.conflict" @click="$emit('like', item.recording)">
                  <Heart :size="18" aria-hidden="true" :fill="likeState(item.recording)?.active ? 'currentColor' : 'none'" />
                </UiIconButton>
                <TrackMenuButton
                  :target="{ ...trackMenuTarget({ kind: 'catalog', recording: item.recording }), queueActions: [
                    { kind: 'open', label: t('audioOpenRecording', { title: item.recording.title }), disabled: !localAudio || audioBusy, run: () => emit('openRecording', item.id) },
                    { kind: 'up', label: t('queueMoveUp', { title: item.recording.title }), disabled: index === 0, run: () => emit('move', item.id, -1) },
                    { kind: 'down', label: t('queueMoveDown', { title: item.recording.title }), disabled: index === items.length - 1, run: () => emit('move', item.id, 1) },
                    { kind: 'remove', label: t('queueRemove', { title: item.recording.title }), run: () => emit('remove', item.id) },
                  ] }"
                />
              </template>
            </CatalogRow>
          </li>
        </UiTrackList>
        <p v-else-if="!contextItems.length" :class="$style.empty">
          <ListMusic :size="24" aria-hidden="true" /> {{ t('queueEmpty') }}
        </p>
      </template>
      <UiTrackList v-else-if="recentItems.length" id="recent-playback-list" compact>
        <li v-for="(item, index) in recentItems" :key="item.keys[0]">
          <CatalogRow
            v-if="item.track.kind === 'catalog'" compact :entry="{ kind: 'recording', recording: item.track.recording }"
            :album="item.track.album" :discovery-artwork="item.track.discoveryArtwork"
            :download="downloadItems?.find(download => download.recording_id === (item.track.kind === 'catalog' ? item.track.recording.id : undefined))"
            :disabled="audioBusy" :position="index + 1" :playing="playing" :active="Boolean(activeTrackKey && item.keys.includes(activeTrackKey))"
            :play-label="localAudio ? t('trackPlay', { title: item.track.recording.title }) : undefined" @play="$emit('playRecent', item.track)"
          >
            <template #actions>
              <TrackDownloadButton
                v-if="localAudio" row compact :title="item.track.recording.title" :recording-id="item.track.recording.id" :downloaded="downloadedIds?.has(item.track.recording.id)"
                :downloading="pendingIds?.has(item.track.recording.id)" :disabled="downloadedIds?.has(item.track.recording.id) && (audioBusy || downloadBusy)"
                @download="$emit('download', item.track.recording)"
              />
              <UiIconButton v-if="likeState(item.track.recording)" compact data-track-row-action="like" :label="t('trackLike', { title: item.track.recording.title })" :pressed="likeState(item.track.recording)?.active" :disabled="likeSaving || likeState(item.track.recording)?.conflict" @click="$emit('like', item.track.recording)">
                <Heart :size="18" aria-hidden="true" :fill="likeState(item.track.recording)?.active ? 'currentColor' : 'none'" />
              </UiIconButton>
              <TrackMenuButton :target="trackMenuTarget(item.track)" />
            </template>
          </CatalogRow>
          <UiTrackRow
            v-else :title="item.track.track.title" compact
            :data-discovery-track="item.track.kind === 'discovery' ? item.track.track.id : undefined"
            :subtitle="item.track.kind === 'discovery' ? credits.label(item.track.track) : item.track.track.channel ?? undefined"
            :artwork="item.track.kind === 'discovery' ? item.track.artwork : undefined"
            :album="item.track.kind === 'discovery' ? item.track.track.album?.title : undefined"
            :position="index + 1" :playing="playing" :active="Boolean(activeTrackKey && item.keys.includes(activeTrackKey))" :disabled="audioBusy"
            :play-label="localAudio ? t('trackPlay', { title: item.track.track.title }) : undefined" @play="$emit('playRecent', item.track)"
          >
            <template #actions>
              <PlaybackLikeButton :track="item.track" />
              <TrackMenuButton :target="trackMenuTarget(item.track)" />
            </template>
          </UiTrackRow>
        </li>
      </UiTrackList>
      <p v-else :class="$style.empty">
        <History :size="24" aria-hidden="true" /> {{ t('recentlyPlayedEmpty') }}
      </p>
    </UiPanel>
  </aside>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.playback-shell {
  overflow: auto;
  min-inline-size: 0;
  animation: panel-enter var(--motion-duration) var(--motion-ease) both;
}

.lyrics-shell {
  min-block-size: 0;
  overflow: hidden;
}

.lyrics-content {
  display: flex;
  flex-direction: column;
  block-size: 100%;
  min-block-size: 0;
  padding: var(--space-sm);
}

.playback {
  min-block-size: 100%;
  padding: var(--space-sm);
}

.tabs {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  border-block-end: var(--panel-divider-width) solid var(--color-panel-border);
  padding-block-end: var(--space-xs);
}

.tabs button {
  @include type.text-style(secondary);

  padding-inline: var(--space-sm);
}

:where(.playback-shell) [aria-pressed='true'] {
  color: var(--color-accent);
  background: transparent;
  box-shadow: inset 0 -2px var(--color-accent);
}

:where(.playback-shell) ul {
  padding: 0;
  margin: var(--space-xs) 0;
  list-style: none;
}

.close {
  margin-inline-start: auto;
}

.empty {
  display: grid;
  justify-items: center;
  gap: var(--space-sm);
  margin: var(--space-xl) var(--space-sm);

  @include type.text-align-center;

  color: var(--color-text-secondary);
}

.empty svg {
  color: var(--color-accent);
}

.error {
  color: var(--color-error);
}

@keyframes panel-enter {
  from {
    opacity: 0;
    transform: translateX(0.75rem);
  }

  to {
    opacity: 1;
    transform: translateX(0);
  }
}

@media (prefers-reduced-motion: reduce) {
  .playback-shell {
    animation: none;
  }
}
</style>
