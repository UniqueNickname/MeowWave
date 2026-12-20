<script setup lang="ts">
import type { CatalogTrack } from '../../../shared/platform'
import type { PlaybackTrack } from '../model/usePlaybackContext'
import { Heart } from '@lucide/vue'
import { computed, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton } from '../../../shared/ui'
import { usePlaybackLikes } from '../model/playbackLikes'
import { playbackTrackKey } from '../model/usePlaybackContext'

const props = defineProps<{ track: PlaybackTrack; showUnavailable?: boolean }>()
const { t } = useI18n()
const likes = usePlaybackLikes()
const resolved = shallowRef<CatalogTrack>()
const key = computed(() => playbackTrackKey(props.track))
watch([key, () => likes?.revision(), () => likes?.trackLikes.profile()], async ([next, , owner], [previous, , priorOwner], onCleanup) => {
  if (next !== previous || owner !== priorOwner) resolved.value = undefined
  if (!likes || props.track.kind === 'catalog') return
  if (props.track.kind === 'discovery') {
    likes.trackLikes.loadDiscovery([props.track.track.id])
    return
  }
  let current = true
  onCleanup(() => { current = false })
  const record = await likes.resolve(props.track)
  if (current) resolved.value = record ?? undefined
}, { immediate: true })
const recording = computed(() => {
  if (props.track.kind === 'catalog') return props.track.recording
  if (props.track.kind === 'discovery') {
    const value = likes?.trackLikes.discoveryState(props.track.track.id)
    return value?.kind === 'known' ? value.recording : undefined
  }
  return resolved.value
})
const state = computed(() => props.track.kind === 'discovery'
  ? likes?.trackLikes.discoveryLike(props.track.track.id)
  : recording.value && likes?.state(recording.value))
const title = computed(() => props.track.kind === 'catalog' ? props.track.recording.title : props.track.track.title)
const resolvingIdentity = computed(() => props.track.kind === 'discovery'
  && (!likes?.trackLikes.discoveryFresh(props.track.track.id) || likes.trackLikes.discoveryPublicationPending(props.track.track.id)))
function toggle() {
  if (resolvingIdentity.value) return
  if (recording.value && state.value && !state.value.conflict) likes?.toggle(recording.value)
}
</script>

<template>
  <UiIconButton
    v-if="state || showUnavailable" compact data-track-row-action="like" :label="t('trackLike', { title })" :pressed="state?.active ?? false"
    :disabled="!state || !recording || resolvingIdentity || likes?.saving() || state.conflict" @click="toggle"
  >
    <Heart :size="18" aria-hidden="true" :fill="state?.active ? 'currentColor' : 'none'" />
  </UiIconButton>
  <slot v-else />
</template>
