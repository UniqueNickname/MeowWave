<script setup lang="ts">
import type { CatalogTrack } from '../../../shared/platform'
import type { PlaybackTrack } from '../model/usePlaybackContext'
import { Heart } from '@lucide/vue'
import { computed, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton } from '../../../shared/ui'
import { usePlaybackLikes } from '../model/playbackLikes'
import { playbackTrackKey } from '../model/usePlaybackContext'

const props = defineProps<{ track: PlaybackTrack }>()
const { t } = useI18n()
const likes = usePlaybackLikes()
const resolved = shallowRef<CatalogTrack>()
const key = computed(() => playbackTrackKey(props.track))
watch([key, () => likes?.revision()], async ([next], [previous], onCleanup) => {
  if (next !== previous) resolved.value = undefined
  if (!likes || props.track.kind === 'catalog') return
  let current = true
  onCleanup(() => { current = false })
  const record = await likes.resolve(props.track)
  if (current) resolved.value = record ?? undefined
}, { immediate: true })
const recording = computed(() => props.track.kind === 'catalog' ? props.track.recording : resolved.value)
const state = computed(() => recording.value && likes?.state(recording.value))
const title = computed(() => props.track.kind === 'catalog' ? props.track.recording.title : props.track.track.title)
function toggle() {
  if (recording.value && state.value && !state.value.conflict) likes?.toggle(recording.value)
}
</script>

<template>
  <UiIconButton
    v-if="state" compact :label="t('trackLike', { title })" :pressed="state.active"
    :disabled="likes?.saving() || state.conflict" @click="toggle"
  >
    <Heart :size="18" aria-hidden="true" :fill="state.active ? 'currentColor' : 'none'" />
  </UiIconButton>
  <slot v-else />
</template>
