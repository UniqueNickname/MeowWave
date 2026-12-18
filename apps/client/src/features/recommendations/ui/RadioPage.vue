<script setup lang="ts">
import type { ContextItem } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem } from '../../../shared/platform'
import type { RadioView } from '../model/useRadioPlayback'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiTrackList } from '../../../shared/ui'
import RadioHeader from './RadioHeader.vue'
import RadioTrackRow from './RadioTrackRow.vue'

const props = defineProps<{ station?: RadioView; requestedTitle?: string; canStart?: boolean; playing?: boolean; waiting?: boolean; downloads?: DownloadItem[] }>()
defineEmits<{ home: []; start: []; retry: []; play: [item: ContextItem] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const groups = computed(() => ([
  { label: 'radioUpcoming', rows: props.station?.upcoming ?? [] },
  { label: 'radioPlayed', rows: props.station?.played ?? [] },
] as const).filter(group => group.label === 'radioUpcoming' || group.rows.length > 0))
const endedLabel = computed(() => !props.station?.fixedSnapshot
  ? 'radioFindMore'
  : props.station.played.length > 0 ? 'radioReplay' : 'radioRetry')
const downloads = computed(() => new Map(props.downloads?.map(item => [item.recording_id, item])))

function download(item: ContextItem) {
  return item.track.kind === 'catalog' ? downloads.value.get(item.track.recording.id) : undefined
}
</script>

<template>
  <RadioHeader :station="station" :requested-title="requestedTitle" />
  <div id="radio-page" :class="$style.page">
    <template v-if="station && station.status !== 'idle'">
      <section :class="$style.now" :aria-label="t('radioNowPlaying')">
        <h2>{{ t('radioNowPlaying') }}</h2>
        <UiTrackList v-if="station.current" hide-header actions-width="6rem">
          <li>
            <RadioTrackRow
              :item="station.current" :download="download(station.current)"
              active :playing="playing && !waiting" :disabled="waiting" @play="$emit('play', $event)"
            />
          </li>
        </UiTrackList>
        <div v-if="station.status === 'ended' || station.status === 'error'" :class="$style.controls">
          <UiButton variant="ghost" @click="$emit('retry')">
            {{ t(station.status === 'ended' ? endedLabel : 'radioRetry') }}
          </UiButton>
        </div>
      </section>
      <section v-for="group in groups" :key="group.label">
        <h2>
          {{ t(group.label) }}
        </h2>
        <UiTrackList v-if="group.rows.length" hide-header actions-width="6rem">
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
      <UiButton v-if="canStart" @click="$emit('start')">
        {{ t('recommendationStartRadio') }}
      </UiButton>
      <UiButton variant="ghost" @click="$emit('home')">
        {{ t('home') }}
      </UiButton>
    </section>
  </div>
</template>

<style module lang="scss">
.page {
  padding: var(--space-md);
  min-inline-size: 0;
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

.controls {
  align-items: center;
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.controls:not(:empty) {
  margin-top: var(--space-sm);
}

.empty {
  color: var(--color-text-muted);
}
</style>
