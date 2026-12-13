<script setup lang="ts">
import type { ContextItem } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem } from '../../../shared/platform'
import type { RadioView } from '../model/useRadioPlayback'
import { Radio, SkipForward } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiIconButton, UiTrackList } from '../../../shared/ui'
import RadioTrackRow from './RadioTrackRow.vue'

const props = defineProps<{ station?: RadioView; requestedTitle?: string; canStart?: boolean; playing?: boolean; waiting?: boolean; canNext?: boolean; downloads?: DownloadItem[] }>()
defineEmits<{ home: []; start: []; next: []; retry: []; play: [item: ContextItem] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const groups = computed(() => ([
  { label: 'radioUpcoming', rows: props.station?.upcoming ?? [] },
  { label: 'radioPlayed', rows: props.station?.played ?? [] },
] as const).filter(group => group.label === 'radioUpcoming' || group.rows.length > 0))
const downloads = computed(() => new Map(props.downloads?.map(item => [item.recording_id, item])))

function download(item: ContextItem) {
  return item.track.kind === 'catalog' ? downloads.value.get(item.track.recording.id) : undefined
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
            <RadioTrackRow
              :item="station.current" :download="download(station.current)"
              active :playing="playing" :disabled="waiting" @play="$emit('play', $event)"
            />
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
            <RadioTrackRow
              :item="item" :download="download(item)" :position="position + 1"
              @play="$emit('play', $event)"
            />
          </li>
        </UiTrackList>
        <p v-else :class="$style.empty">
          {{ t('radioNoUpcoming') }}
        </p>
      </section>
    </template>
    <section v-else :class="$style.now">
      <p>{{ requestedTitle || t('radioIdle') }}</p>
      <UiButton v-if="canStart" @click="$emit('start')">{{ t('recommendationStartRadio') }}</UiButton>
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
