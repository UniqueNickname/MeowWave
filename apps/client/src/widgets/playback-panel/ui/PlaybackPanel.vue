<script setup lang="ts">
import type { ContextItem, QueueItem } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack } from '../../../shared/platform'
import { ArrowDown, ArrowUp, FolderOpen, Headphones, History, ListMusic, X } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { UiButton, UiIconButton, UiPanel, UiTrackRow } from '../../../shared/ui'

defineProps<{ items: QueueItem[]; contextItems: ContextItem[]; saveFailed: boolean; localAudio: boolean; audioBusy?: boolean; activeQueueId?: string }>()
defineEmits<{ close: []; move: [id: string, direction: -1 | 1]; remove: [id: string]; openRecording: [id: string]; playItem: [id: string]; playContext: [item: ContextItem]; sources: [recording: CatalogTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const active = defineModel<'queue' | 'recent'>({ required: true })
</script>

<template>
  <aside id="playback-panel" :class="$style['playback-shell']" :aria-label="t('playbackPanel')">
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
          <ul id="playback-context">
            <li v-for="item in contextItems" :key="item.id">
              <CatalogRow
                v-if="item.track.kind === 'catalog'" :entry="{ kind: 'recording', recording: item.track.recording }"
                :disabled="audioBusy" :active="activeQueueId === item.id"
                :play-label="localAudio ? t('trackPlay', { title: item.track.recording.title }) : undefined" @play="$emit('playContext', item)"
              />
              <UiTrackRow
                v-else :title="item.track.track.title"
                :subtitle="item.track.kind === 'discovery' ? item.track.track.artist.name : item.track.track.channel ?? undefined"
                :artwork="item.track.kind === 'discovery' ? item.track.artwork : undefined"
                :active="activeQueueId === item.id" :disabled="audioBusy"
                :play-label="localAudio ? t('trackPlay', { title: item.track.track.title }) : undefined" @play="$emit('playContext', item)"
              />
            </li>
          </ul>
          <h3 v-if="items.length">{{ t('queueManual') }}</h3>
        </template>
        <ul v-if="items.length">
          <li v-for="(item, index) in items" :key="item.id">
            <CatalogRow
              :entry="{ kind: 'recording', recording: item.recording }" :disabled="audioBusy" :active="activeQueueId === item.id"
              :play-label="localAudio ? t('trackPlay', { title: item.recording.title }) : undefined" @play="$emit('playItem', item.id)"
            />
            <div :class="$style.actions">
              <UiIconButton v-if="localAudio" compact :disabled="audioBusy" :label="t('musicSourcesFor', { title: item.recording.title })" @click="$emit('sources', item.recording)">
                <Headphones :size="16" aria-hidden="true" />
              </UiIconButton>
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
            </div>
          </li>
        </ul>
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

:where(.playback-shell) li + li {
  border-block-start: 1px solid var(--color-panel-border);
}

.actions {
  display: flex;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: var(--space-xs);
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
