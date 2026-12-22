<script setup lang="ts">
import type { ComponentPublicInstance } from 'vue'

const props = defineProps<{
  compact: boolean
  split?: boolean
  centered?: boolean
  withQueue: boolean
  withPlayer: boolean
  setMain: (element?: HTMLElement) => void
}>()

function attachMain(element: Element | ComponentPublicInstance | null) {
  props.setMain(element instanceof HTMLElement ? element : undefined)
}
</script>

<template>
  <div :class="[$style.workspace, { [$style['with-queue']]: withQueue, [$style['with-player']]: withPlayer }]" :data-library-layout="compact ? 'compact' : 'expanded'">
    <slot name="topbar" />
    <slot name="library" />
    <main :ref="attachMain" :class="[$style.main, { [$style.split]: split, [$style.centered]: centered }]">
      <slot />
    </main>
    <slot name="queue" />
    <slot name="player" />
  </div>
</template>

<style module lang="scss" src="./WorkspaceLayout.module.scss" />
