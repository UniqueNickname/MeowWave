<script setup lang="ts">
import type { ContextItem, QueueItem } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, DownloadItem } from '../../../shared/platform'
import { ArrowDown, ArrowUp, FolderOpen, History, ListMusic, X } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { TrackMenuButton, trackMenuTarget, useVisibleDiscoveryCredits } from '../../../entities/playback-queue'
import { TrackDownloadButton } from '../../../features/manage-downloads'
import { UiButton, UiIconButton, UiPanel, UiTrackList, UiTrackRow } from '../../../shared/ui'

const props = defineProps<{ items: QueueItem[]; contextItems: ContextItem[]; saveFailed: boolean; localAudio: boolean; audioBusy?: boolean; activeQueueId?: string; playing?: boolean; downloadedIds?: ReadonlySet<string>; downloadItems?: DownloadItem[]; pendingIds?: ReadonlySet<string>; downloadBusy?: boolean }>()
defineEmits<{ close: []; move: [id: string, direction: -1 | 1]; remove: [id: string]; openRecording: [id: string]; playItem: [id: string]; playContext: [item: ContextItem]; download: [recording: CatalogTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const root = ref<HTMLElement>()
const discoveryTracks = computed(() => props.contextItems.flatMap(item => item.track.kind === 'discovery' ? [item.track.track] : []))
const credits = useVisibleDiscoveryCredits(() => root.value, () => discoveryTracks.value)
const active = defineModel<'queue' | 'recent'>({ required: true })
</script>

<template>
  <aside id="playback-panel" ref="root" :class="$style['playback-shell']" :aria-label="t('playbackPanel')">
    <UiPanel :class="$style.playback">
      <div :class="$style.tabs" role="group" :aria-label="t('playbackPanel')">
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
          <h3>{{ t('queuePlaybackContext') }}</h3>
          <UiTrackList id="playback-context">
            <li v-for="(item, index) in contextItems" :key="item.id">
              <CatalogRow
                v-if="item.track.kind === 'catalog'" :entry="{ kind: 'recording', recording: item.track.recording }" :download="downloadItems?.find(download => download.recording_id === (item.track.kind === 'catalog' ? item.track.recording.id : undefined))"
                :album="item.track.album" :discovery-artwork="item.track.discoveryArtwork"
                :disabled="audioBusy" :position="index + 1" :playing="playing" :active="activeQueueId === item.id"
                :play-label="localAudio ? t('trackPlay', { title: item.track.recording.title }) : undefined" @play="$emit('playContext', item)"
              >
                <template #actions>
                  <TrackDownloadButton
                    v-if="localAudio" compact :title="item.track.recording.title" :downloaded="downloadedIds?.has(item.track.recording.id)"
                    :downloading="pendingIds?.has(item.track.recording.id)" :disabled="audioBusy || downloadBusy"
                    @download="$emit('download', item.track.recording)"
                  />
                  <TrackMenuButton :target="trackMenuTarget(item.track)" />
                </template>
              </CatalogRow>
              <UiTrackRow
                v-else :title="item.track.track.title"
                :data-discovery-track="item.track.kind === 'discovery' ? item.track.track.id : undefined"
                :subtitle="item.track.kind === 'discovery' ? credits.label(item.track.track) : item.track.track.channel ?? undefined"
                :artwork="item.track.kind === 'discovery' ? item.track.artwork : undefined" :album="item.track.kind === 'discovery' ? item.track.track.album?.title : undefined"
                :position="index + 1" :playing="playing" :active="activeQueueId === item.id" :disabled="audioBusy"
                :play-label="localAudio ? t('trackPlay', { title: item.track.track.title }) : undefined" @play="$emit('playContext', item)"
              >
                <template #actions>
                  <TrackMenuButton :target="trackMenuTarget(item.track)" />
                </template>
              </UiTrackRow>
            </li>
          </UiTrackList>
          <h3 v-if="items.length">{{ t('queueManual') }}</h3>
        </template>
        <UiTrackList v-if="items.length" actions-width="14rem">
          <li v-for="(item, index) in items" :key="item.id">
            <CatalogRow
              :entry="{ kind: 'recording', recording: item.recording }" :download="downloadItems?.find(download => download.recording_id === item.recording.id)" :disabled="audioBusy" :position="index + 1" :playing="playing" :active="activeQueueId === item.id"
              :play-label="localAudio ? t('trackPlay', { title: item.recording.title }) : undefined" @play="$emit('playItem', item.id)"
            >
              <template #actions>
                <TrackDownloadButton
                  v-if="localAudio" compact :title="item.recording.title" :downloaded="downloadedIds?.has(item.recording.id)"
                  :downloading="pendingIds?.has(item.recording.id)" :disabled="audioBusy || downloadBusy"
                  @download="$emit('download', item.recording)"
                />
                <TrackMenuButton :target="trackMenuTarget({ kind: 'catalog', recording: item.recording })" />
                <UiIconButton
                  v-if="localAudio" compact :disabled="audioBusy"
                  :label="t('audioOpenRecording', { title: item.recording.title })"
                  :title="t('audioOpenRecording', { title: item.recording.title })"
                  @click="$emit('openRecording', item.id)"
                >
                  <FolderOpen :size="16" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton compact :disabled="index === 0" :label="t('queueMoveUp', { title: item.recording.title })" @click="$emit('move', item.id, -1)">
                  <ArrowUp :size="16" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton compact :disabled="index === items.length - 1" :label="t('queueMoveDown', { title: item.recording.title })" @click="$emit('move', item.id, 1)">
                  <ArrowDown :size="16" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton compact :label="t('queueRemove', { title: item.recording.title })" @click="$emit('remove', item.id)">
                  <X :size="16" aria-hidden="true" />
                </UiIconButton>
              </template>
            </CatalogRow>
          </li>
        </UiTrackList>
        <p v-else-if="!contextItems.length" :class="$style.empty">
          <ListMusic :size="24" aria-hidden="true" /> {{ t('queueEmpty') }}
        </p>
      </template>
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
}

.playback {
  min-block-size: 100%;
  padding: var(--space-sm);
}

.tabs {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  border-block-end: 1px solid var(--color-panel-border);
  padding-block-end: var(--space-xs);
}

.tabs button {
  @include type.text-style(secondary);

  padding-inline: var(--space-sm);
}

:where(.playback-shell) [aria-pressed='true'] {
  background: var(--color-selected);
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
  text-align: center;
  color: var(--color-text-secondary);
}

.empty svg {
  color: var(--color-accent);
}

.error {
  color: var(--color-error);
}
</style>
