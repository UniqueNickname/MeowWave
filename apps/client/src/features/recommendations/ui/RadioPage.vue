<script setup lang="ts">
import type { ContextItem, PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RadioView } from '../model/useRadioPlayback'
import { Radio, SkipForward } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { TrackMenuButton, trackMenuTarget } from '../../../entities/playback-queue'
import { UiButton, UiIconButton, UiTrackList, UiTrackRow } from '../../../shared/ui'

const props = defineProps<{ station?: RadioView; playing?: boolean; waiting?: boolean; canNext?: boolean }>()
defineEmits<{ home: []; next: []; retry: []; play: [item: ContextItem] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const groups = computed(() => [
  { label: 'radioUpcoming', rows: props.station?.upcoming ?? [], empty: 'radioNoUpcoming' },
  { label: 'radioPlayed', rows: props.station?.played ?? [], empty: 'radioNoPlayed' },
] as const)

function title(track: PlaybackTrack) {
  return track.kind === 'catalog' ? track.recording.title : track.track.title
}

function artist(track: PlaybackTrack) {
  if (track.kind === 'catalog') return track.recording.artists.map(credit => credit.name).join(', ')
  if (track.kind === 'discovery') return track.track.artist.name
  return track.track.artists?.join(', ') || track.track.channel || undefined
}
</script>

<template>
  <div id="radio-page" :class="$style.page">
    <template v-if="station && station.status !== 'idle'">
      <section :class="$style.now" :aria-label="t('radioNowPlaying')">
        <div :class="$style['station-title']">
          <Radio :size="24" aria-hidden="true" />
          <h2>
            {{ station.title || t('radioNowPlaying') }}
          </h2>
        </div>
        <UiTrackList v-if="station.current" hide-header actions-width="3rem">
          <li>
            <UiTrackRow
              :title="title(station.current.track)" :subtitle="artist(station.current.track)"
              :play-label="t('trackPlay', { title: title(station.current.track) })"
              active :playing="playing" :disabled="waiting" @play="$emit('play', station.current)"
            >
              <template #actions>
                <TrackMenuButton :target="trackMenuTarget(station.current.track)" />
              </template>
            </UiTrackRow>
          </li>
        </UiTrackList>
        <div :class="$style.controls">
          <UiIconButton
            v-if="canNext" :label="t('audioNext')" :disabled="station.status === 'starting'"
            @click="$emit('next')"
          >
            <SkipForward :size="19" aria-hidden="true" />
          </UiIconButton>
          <p v-if="station.status === 'starting' || station.status === 'refilling' || station.status === 'ended'" role="status">
            {{ t(station.status === 'starting' ? 'radioStarting' : station.status === 'refilling' ? 'radioRefilling' : 'radioEnded') }}
          </p>
          <UiButton v-if="station.status === 'ended'" variant="ghost" @click="$emit('retry')">
            {{ t('radioFindMore') }}
          </UiButton>
        </div>
        <div v-if="station.status === 'error'" :class="$style.controls">
          <p role="alert">
            {{ t('recommendationRadioError') }}
          </p>
          <UiButton variant="ghost" @click="$emit('retry')">
            {{ t('radioRetry') }}
          </UiButton>
        </div>
      </section>
      <section v-for="group in groups" :key="group.label">
        <h2>
          {{ t(group.label) }}
        </h2>
        <UiTrackList v-if="group.rows.length" hide-header actions-width="3rem">
          <li v-for="(item, position) in group.rows" :key="item.id">
            <UiTrackRow
              :title="title(item.track)" :subtitle="artist(item.track)" :position="position + 1"
              :play-label="t('trackPlay', { title: title(item.track) })" @play="$emit('play', item)"
            >
              <template #actions>
                <TrackMenuButton :target="trackMenuTarget(item.track)" />
              </template>
            </UiTrackRow>
          </li>
        </UiTrackList>
        <p v-else :class="$style.empty">
          {{ t(group.empty) }}
        </p>
      </section>
    </template>
    <section v-else :class="$style.now">
      <p>{{ t('radioIdle') }}</p>
      <UiButton variant="ghost" @click="$emit('home')">
        {{ t('home') }}
      </UiButton>
    </section>
  </div>
</template>

<style module lang="scss">
.page {
  display: grid;
  gap: var(--space-lg);
}

.page h2 {
  margin-block: 0 var(--space-sm);
}

.now {
  background: var(--color-elevated);
  border-radius: var(--radius-panel);
  padding: var(--space-md);
}

.station-title,
.controls {
  align-items: center;
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.controls p {
  margin: 0;
}

.controls:not(:empty) {
  margin-top: var(--space-sm);
}

.empty {
  color: var(--color-text-muted);
}
</style>
