<script setup lang="ts">
import { Disc3, Heart, ListMusic, Music2, UserRound } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useAndroidArtwork } from '../model/useAndroidArtwork'

const props = defineProps<{ kind: 'artist' | 'release' | 'recording' | 'playlist' | 'liked', id?: string, recordingId?: string, releaseId?: string, providerId?: string, artistId?: string, artwork?: string | null }>()
const cache = useAndroidArtwork()
const element = ref<HTMLElement>()
const visible = ref(false)
const failed = ref(false)
let observer: IntersectionObserver | undefined
const recordingKey = computed(() => `recording:${props.kind === 'playlist' ? props.recordingId : props.id}`)
const useRelease = computed(() => props.releaseId && (props.kind === 'recording' || props.kind === 'playlist')
  && cache?.cache.get(`release:${props.releaseId}`) !== null)
const requestKind = computed(() => {
  if (props.kind === 'release' && props.providerId && props.artistId && !props.id) return 'album'
  if (useRelease.value) return 'release'
  return props.kind === 'playlist' || props.kind === 'liked' ? 'recording' : props.kind
})
const requestId = computed(() => requestKind.value === 'album' ? props.providerId : useRelease.value ? props.releaseId : props.kind === 'playlist' ? props.recordingId : props.id)
const localCover = computed(() => {
  if (props.artwork) return props.artwork
  const images = cache?.downloaded.value
  if (props.kind === 'release') return images?.get(`release:${props.id}`)
  if (props.kind === 'recording' || props.kind === 'playlist') {
    return images?.get(recordingKey.value) ?? images?.get(`release:${props.releaseId}`)
  }
  return null
})
const url = computed(() => localCover.value || (requestId.value ? cache?.cache.get(`${requestKind.value}:${requestId.value}`) : null))
const icon = computed(() => ({ artist: UserRound, release: Disc3, recording: Music2, playlist: ListMusic, liked: Heart })[props.kind])
watch([requestKind, requestId, visible, localCover, url], (_, __, cleanup) => {
  failed.value = false
  if (visible.value && !localCover.value && requestId.value && props.kind !== 'liked' && cache) {
    cleanup(cache.request(requestKind.value, requestId.value, props.artistId))
  }
})
onMounted(() => {
  observer = new IntersectionObserver(records => { visible.value = records.some(row => row.isIntersecting) }, { rootMargin: '100px' })
  if (element.value) observer.observe(element.value)
})
onUnmounted(() => observer?.disconnect())
</script>

<template>
  <span ref="element" :class="[$style.cover, { [$style.artist]: kind === 'artist', [$style.liked]: kind === 'liked' }]" aria-hidden="true">
    <img v-if="url && !failed" :src="url" alt="" loading="lazy" @error="failed = true">
    <component :is="icon" v-else :size="24" :fill="kind === 'liked' ? 'currentColor' : 'none'" />
  </span>
</template>

<style module lang="scss">
.cover {
  position: relative;
  display: grid;
  place-items: center;
  flex: none;
  inline-size: 100%;
  aspect-ratio: 1;
  border-radius: var(--mobile-cover-radius, var(--radius-artwork));
  background: var(--color-field);
  color: var(--color-text-secondary);
  overflow: hidden;
}

.cover img {
  display: block;
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.artist {
  border-radius: 50%;
}

.liked {
  background: var(--fill-favorite);
  color: var(--color-text-primary);
}

/* Android 10 WebView 74 predates CSS aspect-ratio. The same square
   must exist before the image loads, even in an empty card. */
@supports not (aspect-ratio: 1) {
  .cover {
    display: block;
    block-size: 0;
    padding-top: 100%;
  }

  .cover img {
    position: absolute;
    top: 0;
    left: 0;
    width: 100%;
    height: 100%;
  }

  .cover > svg {
    position: absolute;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
  }
}
</style>
