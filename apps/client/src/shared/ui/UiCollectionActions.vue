<script setup lang="ts">
import type { AppLocale, Messages } from '../i18n'
import { Play, Shuffle } from '@lucide/vue'
import { nextTick, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import UiButton from './UiButton.vue'
import UiIconButton from './UiIconButton.vue'

const props = defineProps<{ playable?: boolean; busy?: boolean; headerTarget?: string; caption?: boolean }>()
defineEmits<{ play: [shuffle: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const target = shallowRef<HTMLElement | null>(null)
watch(() => props.headerTarget, async (id, _, onCleanup) => {
  let active = true
  onCleanup(() => { active = false })
  await nextTick()
  if (active) target.value = id ? document.getElementById(id) : null
}, { immediate: true, flush: 'post' })
</script>

<template>
  <Teleport :to="target ?? 'body'" :disabled="!target">
    <div data-collection-actions :class="[$style.actions, { [$style.attached]: target || caption }]">
      <UiButton v-if="playable && (target || caption)" variant="primary" :aria-label="t('collectionPlay')" :disabled="busy" @click="$emit('play', false)">
        <Play :size="18" fill="currentColor" aria-hidden="true" /> {{ t('collectionListen') }}
      </UiButton>
      <UiIconButton v-else-if="playable" variant="primary" :class="$style.play" :label="t('collectionPlay')" :disabled="busy" @click="$emit('play', false)">
        <Play :size="22" aria-hidden="true" />
      </UiIconButton>
      <UiIconButton v-if="playable" :label="t('collectionShuffle')" :disabled="busy" @click="$emit('play', true)">
        <Shuffle :size="20" aria-hidden="true" />
      </UiIconButton>
      <slot />
    </div>
  </Teleport>
</template>

<style module lang="scss">
.actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-sm);
  padding-block: var(--space-xs) var(--space-md);
}

.attached {
  padding: 0;
}

.play {
  inline-size: 3rem;
  block-size: 3rem;
}

.play svg {
  fill: currentcolor;
}
</style>
