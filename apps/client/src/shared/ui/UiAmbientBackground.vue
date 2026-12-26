<script setup lang="ts">
import { ref, watch } from 'vue'

const props = defineProps<{ candidates: readonly string[]; defaultImage: string }>()
const emit = defineEmits<{ displayed: [source: string] }>()
const image = ref('')
watch(image, source => emit('displayed', source))

watch(() => props.candidates, async (candidates, _, onCleanup) => {
  let current = true
  onCleanup(() => { current = false })
  for (const source of candidates) {
    if (image.value === source) return
    const candidate = new Image()
    candidate.src = source
    try {
      await candidate.decode()
      if (current) image.value = source
      return
    } catch {
      if (!current) return
    }
  }
  if (current) image.value = ''
}, { immediate: true })
</script>

<template>
  <div :class="[$style.backdrop, { [$style.contextual]: image && image !== defaultImage }]" aria-hidden="true" data-ambient-background>
    <Transition :enter-active-class="$style.enter" :enter-from-class="$style.transparent" :leave-active-class="$style.leave" :leave-to-class="$style.transparent">
      <img v-if="image" :key="image" :src="image" alt="" :class="$style.image">
    </Transition>
    <div v-if="image" :class="$style.scrim" data-ambient-scrim />
  </div>
</template>

<style module lang="scss">
.backdrop {
  position: absolute;
  inset: 0;
  overflow: hidden;
  background: transparent;
  pointer-events: none;
  isolation: isolate;
}

.image {
  position: absolute;
  inset: 0;
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
  object-position: var(--ambient-image-position, center);
}

.scrim {
  position: absolute;
  inset: 0;
  z-index: 2;
  background: var(--ambient-background-scrim, linear-gradient(180deg, rgb(0 0 0 / 15%), rgb(0 0 0 / 94%)));
}

.contextual .image {
  object-position: center;
}

.contextual .scrim {
  background: var(--ambient-context-scrim, linear-gradient(180deg, rgb(9 13 33 / 42%), rgb(9 13 33 / 97%)));
}

.enter {
  z-index: 1;
  transition: opacity var(--motion-background-duration, 360ms) ease;
}

.leave {
  z-index: 0;
  transition: opacity var(--motion-background-duration, 360ms) ease;
}

.transparent {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .enter, .leave {
    transition: none;
  }
}
</style>
