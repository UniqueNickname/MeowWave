<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidPlaybackControl, AndroidPlaybackSnapshot } from '../../../shared/platform'
import { ChevronDown, Heart, ListMusic, MicVocal, Pause, Play, Repeat, Repeat1, Shuffle, SkipBack, SkipForward } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount } from '../../../shared/platform'
import { UiIconButton } from '../../../shared/ui'
import { playbackError } from '../model/useAndroidPlayback'

import AndroidMobileCover from './AndroidMobileCover.vue'

const props = defineProps<{ snapshot?: AndroidPlaybackSnapshot, busy: boolean, error: string, full: boolean, cover?: string | null, control: (command: AndroidPlaybackControl) => Promise<void> }>()
defineEmits<{ open: [], close: [], queue: [], lyrics: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const liked = ref(false)
const likeBusy = ref(false)
const likeError = ref(false)
const preview = ref<number | null>(null)
const message = computed(() => props.error || (props.snapshot?.error ? playbackError(props.snapshot.error) : ''))
const canControl = computed(() => !props.busy && !!props.snapshot?.current && props.snapshot.loaded)
const progress = computed(() => Math.min(100, 100 * (props.snapshot?.position_ms ?? 0) / Math.max(1, props.snapshot?.duration_ms ?? 0)))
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
function seek(event: Event) {
  preview.value = null
  void props.control({ action: 'seek', position_ms: Number((event.target as HTMLInputElement).value) })
}
</script>

<template>
  <section v-if="snapshot?.current" :class="[$style.player, full ? $style.full : $style.mini]" :aria-label="t('androidPlayer.title')">
    <header v-if="full" :class="$style.header">
      <UiIconButton :label="t('androidMobile.closePlayer')" @click="$emit('close')">
        <ChevronDown />
      </UiIconButton>
      <strong>{{ t('androidPlayer.title') }}</strong>
      <UiIconButton :label="t('androidPersonal.lyrics')" @click="$emit('lyrics')">
        <MicVocal />
      </UiIconButton>
      <UiIconButton :label="t('androidMobile.queue')" @click="$emit('queue')">
        <ListMusic />
      </UiIconButton>
    </header>
    <button v-if="!full" type="button" :class="$style.identity" :aria-label="t('androidMobile.openPlayer')" @click="$emit('open')">
      <span :class="$style.cover"><AndroidMobileCover :id="snapshot.current.recording_id" kind="recording" :artwork="cover" /></span>
      <span :class="$style.text"><strong>{{ snapshot.current.title }}</strong><span>{{ snapshot.current.artist }}</span></span>
    </button>
    <template v-else>
      <div :class="$style.artwork">
        <AndroidMobileCover :id="snapshot.current.recording_id" kind="recording" :artwork="cover" />
      </div>
      <div :class="$style.title">
        <strong>{{ snapshot.current.title }}</strong><span>{{ snapshot.current.artist }}</span>
      </div>
      <div :class="$style.seek">
        <input type="range" min="0" :max="Math.max(snapshot.duration_ms, 1)" :value="preview ?? snapshot.position_ms" :disabled="!canControl || !snapshot.duration_ms" :aria-label="t('androidPlayer.seek')" @input="preview = Number(($event.target as HTMLInputElement).value)" @change="seek">
        <div><span>{{ duration(preview ?? snapshot.position_ms) }}</span><span>{{ duration(snapshot.duration_ms) }}</span></div>
      </div>
    </template>
    <div :class="$style.controls">
      <UiIconButton v-if="full" :label="t('androidPlayer.shuffle')" :pressed="snapshot.shuffle" :disabled="!canControl" @click="control({action:'shuffle',enabled:!snapshot.shuffle})">
        <Shuffle />
      </UiIconButton>
      <UiIconButton v-if="full" :label="t('androidPlayer.previous')" :disabled="!canControl" @click="control({action:'previous'})">
        <SkipBack />
      </UiIconButton>
      <UiIconButton v-if="!full" :label="t('androidMobile.queue')" @click="$emit('queue')">
        <ListMusic :size="21" />
      </UiIconButton>
      <UiIconButton :variant="full ? 'primary' : 'ghost'" :label="t(snapshot.play_when_ready ? 'androidPlayer.pause' : 'androidPlayer.play')" :disabled="!canControl" @click="control({ action: snapshot.play_when_ready ? 'pause' : 'play' })">
        <Pause v-if="snapshot.play_when_ready" :size="24" /><Play v-else :size="24" />
      </UiIconButton>
      <UiIconButton v-if="full" :label="t('androidPlayer.next')" :disabled="!canControl" @click="control({action:'next'})">
        <SkipForward />
      </UiIconButton>
      <UiIconButton v-if="full" :label="t(snapshot.repeat === 2 ? 'androidPlayer.repeatOne' : 'androidPlayer.repeat')" :pressed="!!snapshot.repeat" :disabled="!canControl" @click="control({action:'repeat',mode:snapshot.repeat === 0 ? 1 : snapshot.repeat === 1 ? 2 : 0})">
        <Repeat1 v-if="snapshot.repeat === 2" /><Repeat v-else />
      </UiIconButton>
      <UiIconButton :label="t('androidMobile.liked')" :pressed="liked" :disabled="likeBusy || likeError" @click="like">
        <Heart :fill="liked ? 'currentColor' : 'none'" :size="21" />
      </UiIconButton>
    </div>
    <progress v-if="!full" :class="$style.progress" :value="progress" max="100" :aria-label="t('androidPlayer.seek')" />
    <p v-if="message || likeError" role="alert" :class="$style.error">
      {{ message ? t(message) : t('androidMobile.error') }}
    </p>
    <p v-else-if="full && snapshot.buffering" role="status">
      {{ t('androidPlayer.buffering') }}
    </p>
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
  padding: 8px;
  gap: 0;
  border: 1px solid var(--glass-border);
  border-radius: 22px;
  background: var(--fill-panel), var(--color-background);
}

.identity {
  display: flex;
  align-items: center;
  flex: 1 1 0;
  min-inline-size: 0;
  min-block-size: 48px;
  gap: 0;
  border: 0;
  padding: 0;
  color: inherit;
  background: transparent;

  @include type.text-inherit;
  @include type.text-align-start;
}

.cover, .artwork {
  display: grid;
  place-items: center;
  overflow: hidden;
  flex: none;
  border-radius: var(--radius-artwork);
  background: var(--color-field);
  color: var(--color-text-secondary);
}

.cover {
  inline-size: 44px;
  block-size: 44px;
  border-radius: 10px;
}

.cover img, .artwork img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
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

.text span, .title span, .seek {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.controls {
  display: flex;
  flex: none;
  align-items: center;
}

.controls button {
  min-inline-size: 48px;
  min-block-size: 48px;
}

.mini .controls button {
  inline-size: 48px;
  min-inline-size: 48px;
}

.mini .controls button:last-child {
  order: -1;
}

.mini .controls button:first-child {
  order: 2;
}

.progress {
  position: absolute;
  inset-inline: 16px;
  inset-block-end: 0;
  inline-size: calc(100% - 32px);
  block-size: 2px;
  border: 0;
  accent-color: var(--color-accent);
}

.full {
  display: grid;
  align-content: start;
  gap: var(--space-lg);
  padding-block: 8px 20px;
}

.header {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.artwork {
  inline-size: min(100%, 326px);
  aspect-ratio: 1;
  justify-self: center;
}

.title strong {
  @include type.text-heading(title);

  overflow-wrap: anywhere;
}

.seek input {
  inline-size: 100%;
  min-block-size: 48px;
  margin: 0;
  accent-color: var(--color-accent);
}

.seek > div {
  display: flex;
  justify-content: space-between;
}

.progress::-webkit-progress-bar {
  background: var(--color-border);
}

.progress::-webkit-progress-value {
  background: var(--color-accent);
}

.full .controls {
  justify-content: space-between;
  flex-wrap: wrap;
}

.error {
  color: var(--color-negative);
  margin: 0;
  overflow-wrap: anywhere;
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

.mini > * + * {
  margin-inline-start: 4px;
}

.identity > * + * {
  margin-inline-start: 10px;
}
</style>
