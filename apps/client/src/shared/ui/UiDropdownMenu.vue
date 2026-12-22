<script setup lang="ts">
import { Ellipsis } from '@lucide/vue'
import { nextTick, onBeforeUnmount, ref, useId } from 'vue'

interface Action {
  id: string
  label: string
  disabled?: boolean
}

const props = defineProps<{ alignStart?: boolean; label: string; actions: Action[]; triggerId?: string; header?: string; fullSize?: boolean; wideTrigger?: boolean; current?: boolean }>()
const emit = defineEmits<{ select: [id: string] }>()
const id = useId()
const trigger = ref<HTMLButtonElement>()
const menu = ref<HTMLElement>()
const open = ref(false)
const top = ref(0)
const left = ref(0)

function enabledItems() {
  return [...(menu.value?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? [])]
}

function position() {
  if (!trigger.value || !menu.value) return
  const anchor = trigger.value.getBoundingClientRect()
  const width = menu.value.offsetWidth
  const height = menu.value.offsetHeight
  const below = anchor.bottom + 4
  const above = anchor.top - height - 4
  top.value = Math.max(4, Math.min(below + height > window.innerHeight && above >= 4 ? above : below, window.innerHeight - height - 4))
  const inlineStart = props.alignStart ? anchor.left : anchor.right - width
  left.value = Math.max(4, Math.min(inlineStart, window.innerWidth - width - 4))
}

function outside(event: PointerEvent) {
  const target = event.target
  if (target instanceof Node && !trigger.value?.contains(target) && !menu.value?.contains(target)) close(false)
}

function detach() {
  document.removeEventListener('pointerdown', outside)
  window.removeEventListener('resize', position)
  document.removeEventListener('scroll', position, true)
}

function close(restore = true) {
  open.value = false
  detach()
  if (restore) trigger.value?.focus()
}

async function show() {
  if (open.value) {
    close()
    return
  }
  open.value = true
  await nextTick()
  if (!open.value) return
  position()
  document.addEventListener('pointerdown', outside)
  window.addEventListener('resize', position)
  document.addEventListener('scroll', position, true)
  enabledItems()[0]?.focus()
}

function keyboard(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    event.preventDefault()
    close()
    return
  }
  if (event.key === 'Tab') {
    close(false)
    return
  }
  const items = enabledItems()
  if (!items.length) return
  const index = items.indexOf(document.activeElement as HTMLButtonElement)
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault()
    items[(index + (event.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus()
  } else if (event.key === 'Home' || event.key === 'End') {
    event.preventDefault()
    items[event.key === 'Home' ? 0 : items.length - 1]?.focus()
  }
}

function select(action: Action) {
  if (action.disabled) return
  close()
  emit('select', action.id)
}

onBeforeUnmount(detach)
</script>

<template>
  <div :class="$style.dropdown">
    <button
      :id="triggerId" ref="trigger" type="button" :class="[$style.trigger, { [$style.full]: fullSize, [$style.wide]: wideTrigger }]"
      :aria-label="label" :title="label" :aria-current="current ? 'page' : undefined" aria-haspopup="menu" :aria-expanded="open" :aria-controls="open ? id : undefined"
      @click="show" @keydown.down.prevent="show"
    >
      <slot name="trigger">
        <Ellipsis :size="20" aria-hidden="true" />
      </slot>
    </button>
    <div
      v-if="open" :id="id" ref="menu" :class="$style.menu" role="menu" :aria-label="label"
      :style="{ top: `${top}px`, left: `${left}px` }" @keydown="keyboard"
    >
      <div v-if="header" :class="$style.header" role="presentation">
        {{ header }}
      </div>
      <button
        v-for="action in actions" :key="action.id" type="button" role="menuitem"
        :disabled="action.disabled" :aria-label="action.label" @click="select(action)"
      >
        <slot name="action" :action="action">
          {{ action.label }}
        </slot>
      </button>
    </div>
  </div>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.dropdown {
  display: inline-flex;
  flex: none;
}

.trigger {
  display: grid;
  place-items: center;
  inline-size: var(--control-size-compact, 2.25rem);
  block-size: var(--control-size-compact, 2.25rem);
  padding: 0;
  border: 0;
  border-radius: var(--radius-control);
  background: transparent;
  color: var(--color-text-secondary);
  cursor: pointer;
}

.trigger.full {
  inline-size: var(--control-size);
  block-size: var(--control-size);
}

.trigger.wide {
  display: flex;
  inline-size: auto;
  min-inline-size: var(--control-size);
  gap: var(--space-xs);
  padding-inline: var(--space-xs);
}

.trigger:hover, .trigger[aria-expanded='true'] {
  background: var(--color-hover);
  color: var(--color-accent);
}

.menu {
  position: fixed;
  z-index: 20;
  display: grid;
  min-inline-size: min(12rem, calc(100vw - 0.5rem));
  max-inline-size: min(24rem, calc(100vw - 0.5rem));
  max-block-size: calc(100dvh - 0.5rem);
  overflow: auto;
  padding: var(--space-xs);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-elevated);
  box-shadow: var(--panel-shadow);
  animation: floating-enter var(--motion-duration-fast) var(--motion-ease) both;
}

.header {
  padding: var(--space-sm) var(--space-md);
  border-block-end: 1px solid var(--color-border);

  @include type.text-weight(semibold);

  overflow-wrap: anywhere;
}

.menu button {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  min-block-size: 2.5rem;
  padding: var(--space-sm) var(--space-md);
  border: 0;
  border-radius: var(--radius-control);
  background: transparent;
  color: var(--color-text-primary);

  @include type.text-inherit;
  @include type.text-style(secondary);
  @include type.text-align-start;

  cursor: pointer;
}

.menu button:hover:enabled, .menu button:focus-visible {
  background: var(--color-hover);
}

.menu button:disabled {
  color: var(--color-text-muted);
  cursor: default;
}

@media (pointer: coarse) {
  .trigger {
    inline-size: var(--control-size);
    block-size: var(--control-size);
  }
}

@keyframes floating-enter {
  from {
    opacity: 0;
    transform: translateY(-0.25rem);
  }

  to {
    opacity: 1;
    transform: translateY(0);
  }
}

@media (prefers-reduced-motion: reduce) {
  .menu {
    animation: none;
  }
}
</style>
