<script setup lang="ts">
import type { ContextMenuPlacement } from './contextMenuPosition'
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { contextMenuPosition } from './contextMenuPosition'
import { setPlaybackBlocked } from './playbackBlocking'

defineOptions({ inheritAttrs: false })

const props = withDefaults(defineProps<{
  open?: boolean
  dismissible?: boolean
  blur?: boolean
  size?: 'normal' | 'wide' | 'fullscreen' | 'sheet'
  flush?: boolean
  placement?: ContextMenuPlacement
}>(), { open: true, dismissible: true, blur: false, size: 'normal', flush: false })
const emit = defineEmits<{ close: [] }>()
const dialog = ref<HTMLDialogElement>()
const closing = ref(false)
const visible = computed(() => props.open && !closing.value)
let previous: HTMLElement | undefined
const anchoredPosition = ref<{ left: string; top: string }>()
let observer: ResizeObserver | undefined
function position() {
  if (!props.placement || !previous || !dialog.value?.open) {
    anchoredPosition.value = undefined
    return
  }
  const panel = dialog.value
  const { left, top } = contextMenuPosition(previous.getBoundingClientRect(), panel.offsetWidth, panel.offsetHeight, props.placement)
  anchoredPosition.value = { left: `${left}px`, top: `${top}px` }
}
function stopPositioning() {
  observer?.disconnect()
  observer = undefined
  window.removeEventListener('resize', position)
  window.removeEventListener('scroll', position, true)
}
function startPositioning() {
  stopPositioning()
  if (props.placement && dialog.value && previous) {
    observer = new ResizeObserver(position)
    observer.observe(dialog.value)
    observer.observe(previous)
    window.addEventListener('resize', position)
    window.addEventListener('scroll', position, true)
  }
  position()
}
watch(() => props.placement, startPositioning, { flush: 'post' })
const playbackBlocker = Symbol('modal')
const blocksPlayback = () => !props.dismissible && props.blur
watch([() => props.dismissible, () => props.blur], () => {
  setPlaybackBlocked(playbackBlocker, Boolean(dialog.value?.open) && blocksPlayback())
}, { flush: 'sync' })

watch(() => props.open, (open) => {
  if (open) closing.value = false
})

function show(element: Element) {
  const panel = element as HTMLDialogElement
  previous = document.activeElement instanceof HTMLElement ? document.activeElement : undefined
  if (panel.showModal) panel.showModal()
  else panel.setAttribute('open', '')
  setPlaybackBlocked(playbackBlocker, blocksPlayback())
  startPositioning()
}

function restoreFocus() {
  if (!document.querySelector('dialog[open]')) previous?.focus()
}

function finish(element: Element) {
  stopPositioning()
  setPlaybackBlocked(playbackBlocker, false)
  const panel = element as HTMLDialogElement
  if (panel.open) panel.close?.()
  restoreFocus()
  if (closing.value) emit('close')
}

onBeforeUnmount(() => {
  stopPositioning()
  setPlaybackBlocked(playbackBlocker, false)
  if (dialog.value?.open) dialog.value.close?.()
  restoreFocus()
})

function dismiss() {
  if (props.dismissible && visible.value) closing.value = true
}

function outside(event: MouseEvent) {
  if (event.target !== dialog.value) return
  const bounds = dialog.value.getBoundingClientRect()
  if (event.clientX < bounds.left || event.clientX > bounds.right || event.clientY < bounds.top || event.clientY > bounds.bottom) dismiss()
}

defineExpose({ dismiss })
</script>

<template>
  <Transition
    appear :enter-active-class="$style.enter" :appear-active-class="$style.enter" :leave-active-class="$style.leave"
    @enter="show" @after-leave="finish"
  >
    <dialog
      v-if="visible" ref="dialog" v-bind="$attrs" :data-modal-blocking="!dismissible && blur ? 'true' : undefined" :style="anchoredPosition" :data-context-menu="placement || undefined" :class="[$style.dialog, { [$style.blur]: blur, [$style.wide]: size === 'wide', [$style.fullscreen]: size === 'fullscreen', [$style.sheet]: size === 'sheet', [$style.flush]: flush, [$style.anchored]: placement }]"
      @cancel.prevent="dismiss" @click="outside"
    >
      <slot />
    </dialog>
  </Transition>
</template>

<style module lang="scss">
.dialog {
  inline-size: min(28rem, calc(100% - 2rem));
  max-block-size: calc(100% - 2rem);
  overflow: auto;
  padding: var(--space-lg);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-elevated);
  color: var(--color-text-primary);
  box-shadow: var(--panel-shadow);
  transform-origin: center bottom;
}

.wide {
  inline-size: min(32rem, calc(100% - 2rem));
}

.fullscreen {
  inline-size: 100%;
  block-size: 100%;
  max-inline-size: none;
  max-block-size: none;
  margin: 0;
  overflow: hidden;
  border: 0;
  border-radius: 0;
}

.sheet {
  position: fixed;
  inset: auto 0 0;
  inline-size: 100%;
  max-inline-size: none;
  max-block-size: calc(100% - 24px);
  margin: 0;
  border-radius: 24px 24px 0 0;
  background: var(--color-elevated);
}

.sheet.enter {
  animation: sheet-enter var(--motion-duration) var(--motion-ease) both;
}

.sheet.leave {
  animation: sheet-leave var(--motion-duration-exit) ease-in both;
}

@keyframes sheet-enter {
  from {
    transform: translateY(100%);
  }

  to {
    transform: translateY(0);
  }
}

@keyframes sheet-leave {
  to {
    transform: translateY(100%);
  }
}

.flush {
  padding: 0;
}

.dialog::backdrop {
  background: rgb(0 0 0 / 35%);
}

.anchored {
  position: fixed;
  inset: auto;
  inline-size: min(var(--ag-context-menu-width, 334px), calc(100vw - 32px));
  max-block-size: calc(100dvh - 32px);
  margin: 0;
  padding: 8px 7px;
  border: 1px solid var(--glass-border);
  border-radius: var(--ag-context-menu-radius, 24px);
  background: var(--ag-context-menu-fill, var(--color-elevated));
  transform-origin: top center;
}

.anchored::backdrop {
  background: var(--ag-context-menu-scrim, rgb(0 0 0 / 35%));
}

.blur::backdrop {
  backdrop-filter: blur(8px);
  background: rgb(0 0 0 / 45%);
}

.enter {
  animation: modal-enter var(--motion-duration) var(--motion-ease) both;
}

.leave {
  pointer-events: none;
  animation: modal-leave var(--motion-duration-exit) ease-in both;
}

.fullscreen.enter {
  animation: backdrop-enter 220ms ease-out both;
}

.fullscreen.leave {
  animation: backdrop-leave 180ms ease-in both;
}

.enter::backdrop {
  animation: backdrop-enter var(--motion-duration) ease-out both;
}

.leave::backdrop {
  animation: backdrop-leave var(--motion-duration-exit) ease-in both;
}

@keyframes modal-enter {
  from {
    opacity: 0;
    transform: translateY(0.75rem) scale(0.98);
  }

  to {
    opacity: 1;
    transform: translateY(0) scale(1);
  }
}

@keyframes modal-leave {
  to {
    opacity: 0;
    transform: translateY(0.5rem) scale(0.98);
  }
}

@keyframes backdrop-enter {
  from {
    opacity: 0;
  }
}

@keyframes backdrop-leave {
  to {
    opacity: 0;
  }
}

@media (prefers-reduced-motion: reduce) {
  .enter, .leave, .fullscreen.enter, .fullscreen.leave, .sheet.enter, .sheet.leave, .enter::backdrop, .leave::backdrop {
    animation: none;
  }
}
</style>
