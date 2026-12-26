<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidPlaybackControl, AndroidPlaybackSnapshot, AndroidTrack } from '../../../shared/platform'
import { ChevronLeft, Ellipsis, Heart, ListMusic, MicVocal, Pause, Play, Repeat, Repeat1, Shuffle, SkipBack, SkipForward } from '@lucide/vue'
import { computed, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount } from '../../../shared/platform'
import { UiButton, UiIconButton } from '../../../shared/ui'
import { mobilePlaybackTrack } from '../model/mobilePlaybackTrack'
import { playbackError } from '../model/useAndroidPlayback'

import AndroidMobileCover from './AndroidMobileCover.vue'

const props = defineProps<{ snapshot?: AndroidPlaybackSnapshot, busy: boolean, error: string, full: boolean, cover?: string | null, control: (command: AndroidPlaybackControl) => Promise<void> }>()
const emit = defineEmits<{ open: [], close: [], queue: [], lyrics: [], actions: [track: AndroidTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const liked = ref(false)
const likeBusy = ref(false)
const likeError = ref(false)
const preview = ref<number | null>(null)
const actionsBusy = ref(false)
let alive = true
onUnmounted(() => { alive = false })
const message = computed(() => props.error || (props.snapshot?.error ? playbackError(props.snapshot.error) : ''))
const canControl = computed(() => !props.busy && !!props.snapshot?.current && props.snapshot.loaded)
const progress = computed(() => Math.max(0, Math.min(100, 100 * (props.snapshot?.position_ms ?? 0) / Math.max(1, props.snapshot?.duration_ms ?? 0))))
const seekProgress = computed(() => Math.max(0, Math.min(100, 100 * (preview.value ?? props.snapshot?.position_ms ?? 0) / Math.max(1, props.snapshot?.duration_ms ?? 0))))
function duration(ms: number) {
  const seconds = Math.max(0, Math.floor(ms / 1000))
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
watch(() => props.snapshot?.current?.recording_id, async (id, _, invalidate) => {
  let active = true
  invalidate(() => { active = false })
  liked.value = false
  likeError.value = false
  preview.value = null
  if (!id) return
  try { const state = await androidAccount.likeState(id); if (active) liked.value = state.active }
  catch { if (active) likeError.value = true }
}, { immediate: true })
async function like() {
  const id = props.snapshot?.current?.recording_id
  if (!id || likeBusy.value) return
  likeBusy.value = true
  likeError.value = false
  try {
    const state = await androidAccount.setLike(id, !liked.value)
    if (props.snapshot?.current?.recording_id === id) liked.value = state.active
  } catch { likeError.value = true }
  finally { likeBusy.value = false }
}
async function actions() {
  const entry = props.snapshot?.current
  if (!entry || actionsBusy.value) return
  actionsBusy.value = true
  try {
    const track = await mobilePlaybackTrack(entry)
    if (alive && props.full && props.snapshot?.current?.id === entry.id) emit('actions', track)
  } finally { actionsBusy.value = false }
}
function seek(event: Event) {
  preview.value = null
  void props.control({ action: 'seek', position_ms: Number((event.target as HTMLInputElement).value) })
}
</script>

<template>
  <section v-if="snapshot?.current" :class="[$style.player, full ? $style.full : $style.mini]" :aria-label="t('androidPlayer.title')">
    <template v-if="full">
      <header :class="$style.header">
        <UiIconButton :label="t('androidMobile.closePlayer')" @click="$emit('close')">
          <ChevronLeft :size="24" />
        </UiIconButton>
        <h1>{{ t('androidPlayer.nowPlaying') }}</h1>
        <UiIconButton :label="t('androidMobile.moreActions')" :busy="actionsBusy" @click="actions">
          <Ellipsis :size="24" />
        </UiIconButton>
      </header>
      <div :class="$style.body">
        <div :class="$style.artwork">
          <AndroidMobileCover :id="snapshot.current.recording_id" kind="recording" :artwork="cover" />
        </div>
        <div :class="$style['title-row']">
          <div :class="$style.title">
            <strong>{{ snapshot.current.title }}</strong><span>{{ snapshot.current.artist }}</span>
          </div>
          <UiIconButton :label="t('androidMobile.liked')" :pressed="liked" :disabled="likeBusy || likeError" @click="like">
            <Heart :fill="liked ? 'currentColor' : 'none'" :size="28" />
          </UiIconButton>
        </div>
        <div :class="$style.seek">
          <input type="range" min="0" :max="Math.max(snapshot.duration_ms, 1)" :value="preview ?? snapshot.position_ms" :style="{ '--seek-progress': `${seekProgress}%` }" :disabled="!canControl || !snapshot.duration_ms" :aria-label="t('androidPlayer.seek')" @input="preview = Number(($event.target as HTMLInputElement).value)" @change="seek">
          <div><span>{{ duration(preview ?? snapshot.position_ms) }}</span><span>{{ duration(snapshot.duration_ms) }}</span></div>
        </div>
        <div :class="$style.transport">
          <UiIconButton :label="t('androidPlayer.shuffle')" :pressed="snapshot.shuffle" :disabled="!canControl" @click="control({action:'shuffle',enabled:!snapshot.shuffle})">
            <Shuffle :size="24" />
          </UiIconButton>
          <UiIconButton :label="t('androidPlayer.previous')" :disabled="!canControl" @click="control({action:'previous'})">
            <SkipBack :size="22" fill="currentColor" />
          </UiIconButton>
          <UiIconButton variant="primary" :class="$style['main-control']" :label="t(snapshot.play_when_ready ? 'androidPlayer.pause' : 'androidPlayer.play')" :disabled="!canControl" @click="control({ action: snapshot.play_when_ready ? 'pause' : 'play' })">
            <Pause v-if="snapshot.play_when_ready" :size="28" fill="currentColor" /><Play v-else :size="28" fill="currentColor" />
          </UiIconButton>
          <UiIconButton :label="t('androidPlayer.next')" :disabled="!canControl" @click="control({action:'next'})">
            <SkipForward :size="22" fill="currentColor" />
          </UiIconButton>
          <UiIconButton :label="t(snapshot.repeat === 2 ? 'androidPlayer.repeatOne' : 'androidPlayer.repeat')" :pressed="!!snapshot.repeat" :disabled="!canControl" @click="control({action:'repeat',mode:snapshot.repeat === 0 ? 1 : snapshot.repeat === 1 ? 2 : 0})">
            <Repeat1 v-if="snapshot.repeat === 2" :size="24" /><Repeat v-else :size="24" />
          </UiIconButton>
        </div>
        <p v-if="message || likeError" role="alert" :class="$style.error">
          {{ message ? t(message) : t('androidMobile.error') }}
        </p>
        <p v-else-if="snapshot.buffering" role="status" :class="$style.status">
          {{ t('androidPlayer.buffering') }}
        </p>
        <div :class="$style.shortcuts">
          <UiButton :aria-label="t('androidPersonal.lyrics')" @click="$emit('lyrics')">
            <MicVocal :size="20" />{{ t('androidPersonal.lyricsTitle') }}
          </UiButton>
          <UiButton @click="$emit('queue')">
            <ListMusic :size="20" />{{ t('androidMobile.queue') }}
          </UiButton>
        </div>
      </div>
    </template>
    <template v-else>
      <button type="button" :class="$style.identity" :aria-label="t('androidMobile.openPlayer')" @click="$emit('open')">
        <span :class="$style.cover"><AndroidMobileCover :id="snapshot.current.recording_id" kind="recording" :artwork="cover" /></span>
        <span :class="$style.text"><strong>{{ snapshot.current.title }}</strong><span>{{ snapshot.current.artist }}</span></span>
      </button>
      <div :class="$style.controls">
        <UiIconButton :label="t('androidMobile.liked')" :pressed="liked" :disabled="likeBusy || likeError" @click="like">
          <Heart :fill="liked ? 'currentColor' : 'none'" :size="21" />
        </UiIconButton>
        <UiIconButton :label="t(snapshot.play_when_ready ? 'androidPlayer.pause' : 'androidPlayer.play')" :disabled="!canControl" @click="control({ action: snapshot.play_when_ready ? 'pause' : 'play' })">
          <Pause v-if="snapshot.play_when_ready" :size="22" fill="currentColor" /><Play v-else :size="22" fill="currentColor" />
        </UiIconButton>
        <UiIconButton :label="t('androidMobile.queue')" @click="$emit('queue')">
          <ListMusic :size="21" />
        </UiIconButton>
      </div>
      <progress :class="$style.progress" :value="progress" max="100" :aria-label="t('androidPlayer.seek')" />
      <p v-if="message || likeError" role="alert" :class="$style.error">
        {{ message ? t(message) : t('androidMobile.error') }}
      </p>
    </template>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.player {
  min-inline-size: 0;
}

.mini {
  position: relative;
  display: flex;
  align-items: center;
  min-block-size: 66px;
  padding: 8px 11px;
  gap: 0;
  border: 1px solid var(--glass-border);
  border-radius: 22px;
  background: var(--ag-mobile-player-fill, var(--fill-panel)), var(--color-background);
}

.identity {
  display: flex;
  align-items: center;
  flex: 1 1 0;
  min-inline-size: 0;
  min-block-size: 48px;
  border: 0;
  padding: 0;
  color: inherit;
  background: transparent;

  @include type.text-inherit;
  @include type.text-align-start;
}

.cover, .artwork {
  overflow: hidden;
  flex: none;
  background: var(--color-field);
  color: var(--color-text-secondary);
}

.cover {
  display: block;
  inline-size: 44px;
  block-size: 44px;
  border-radius: 10px;
}

.cover > span, .artwork > span {
  border-radius: inherit;
}

.text, .title {
  display: grid;
  min-inline-size: 0;
  gap: 2px;
}

.text strong, .text span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.text strong {
  @include type.text-style(body);
  @include type.text-weight(bold);
}

.text span, .seek {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.controls {
  display: flex;
  flex: none;
  align-items: center;
}

.controls button, .transport button, .title-row button, .header button {
  min-inline-size: 48px;
  min-block-size: 48px;
  color: var(--color-text-primary);
}

.controls button[aria-pressed='true'], .transport button[aria-pressed='true'], .title-row button[aria-pressed='true'] {
  color: var(--color-accent);
  background: transparent;
}

.progress {
  position: absolute;
  inset-inline: 16px;
  inset-block-end: 0;
  inline-size: calc(100% - 32px);
  block-size: 3px;
  border: 0;
  border-radius: 2px;
  overflow: hidden;
  accent-color: var(--color-accent);
}

.progress::-webkit-progress-bar {
  background: var(--color-border);
}

.progress::-webkit-progress-value {
  background: var(--color-accent);
  border-radius: 2px;
}

.full {
  display: flex;
  flex-direction: column;
  min-block-size: 100%;
}

.header {
  display: grid;
  grid-template-columns: 48px minmax(0, 1fr) 48px;
  align-items: center;
  min-block-size: 56px;
  margin-inline: -12px;
}

.header h1 {
  margin: 0;
  min-inline-size: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;

  @include type.text-heading(title);
}

.body {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-inline-size: 0;
  margin: 20px 14px 0;
  padding-block-end: 20px;
}

.artwork {
  display: block;
  inline-size: 100%;
  max-inline-size: 326px;
  align-self: center;
  border-radius: 28px;
}

.title-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-block-start: 28px;
  gap: 4px;
}

.title {
  gap: 4px;
}

.title strong {
  @include type.text-heading(title);

  overflow-wrap: anywhere;
}

.title span {
  color: var(--color-text-secondary);
  overflow-wrap: anywhere;

  @include type.text-style(lead);
  @include type.text-weight(bold);
}

.seek {
  margin-block-start: 14px;
}

.seek input {
  display: block;
  appearance: none;
  inline-size: 100%;
  min-block-size: 48px;
  margin: 0;
  padding: 0;
  border: 0;
  background: transparent;
  cursor: pointer;
}

.seek input::-webkit-slider-runnable-track {
  block-size: 5px;
  border-radius: 3px;
  background: linear-gradient(to right, var(--color-accent) var(--seek-progress), var(--color-border) var(--seek-progress));
}

.seek input::-webkit-slider-thumb {
  appearance: none;
  inline-size: 16px;
  block-size: 16px;
  margin-block-start: -5.5px;
  border: 0;
  border-radius: 50%;
  background: var(--color-text-primary);
}

.seek input:focus-visible {
  outline: 2px solid var(--color-focus);
  outline-offset: -2px;
}

.seek input:disabled {
  opacity: 0.65;
  cursor: default;
}

.seek > div {
  display: flex;
  justify-content: space-between;
  margin-block-start: -6px;

  @include type.text-tabular;
}

.transport {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-block-start: 20px;
}

.transport .main-control {
  inline-size: 68px;
  block-size: 68px;
  color: var(--color-on-accent);
}

.shortcuts {
  display: flex;
  align-items: center;
  margin-block-start: auto;
  padding-block-start: 36px;
}

.shortcuts button {
  flex: 1 1 0;
  min-inline-size: 0;
  min-block-size: 48px;
  padding-inline: 8px;
  border-radius: var(--radius-pill);
  background: var(--ag-mobile-control-fill, var(--color-field));
  border-color: var(--glass-border);
  white-space: normal;
}

.shortcuts > * + * {
  margin-inline-start: 16px;
}

.error, .status {
  color: var(--color-negative);
  margin: 8px 0 0;
  overflow-wrap: anywhere;
}

.status {
  color: var(--color-text-secondary);
}

.mini .error {
  position: absolute;
  inset-block-end: 100%;
  inset-inline: 0;
  padding: 8px;
  border-radius: 10px;
  background: var(--color-surface);

  @include type.text-style(secondary);
}

.identity > * + * {
  margin-inline-start: 10px;
}

@media (width <= 360px) {
  .body {
    margin-inline: 0;
  }

  .mini {
    padding-inline: 8px;
  }

  .identity > * + * {
    margin-inline-start: 8px;
  }
}

@media (height <= 680px) {
  .body {
    margin-block-start: 8px;
    padding-block-end: 8px;
  }

  .artwork {
    max-inline-size: 210px;
  }

  .title-row {
    margin-block-start: 14px;
  }

  .seek {
    margin-block-start: 2px;
  }

  .transport {
    margin-block-start: 4px;
  }

  .shortcuts {
    padding-block-start: 12px;
  }
}
</style>
