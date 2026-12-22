<script setup lang="ts" generic="T extends string">
import { Check, ChevronDown } from '@lucide/vue'
import { computed, nextTick, onBeforeUnmount, ref, useId, watch } from 'vue'

const props = defineProps<{ id: string; label: string; options: { value: T; label: string; disabled?: boolean }[]; disabled?: boolean; variant?: 'pill' }>()
const model = defineModel<T>({ required: true })
const listId = useId()
const trigger = ref<HTMLButtonElement>()
const popup = ref<HTMLElement>()
const open = ref(false)
const active = ref(-1)
const style = ref({ top: '0px', left: '0px', width: '0px', maxHeight: '0px' })
const selected = computed(() => props.options.find(option => option.value === model.value))
const enabled = computed(() => props.options.flatMap((option, index) => option.disabled ? [] : [index]))

function position() {
  const anchor = trigger.value?.getBoundingClientRect()
  if (!anchor) return
  const gap = 4
  const below = Math.max(0, window.innerHeight - anchor.bottom - gap * 2)
  const above = Math.max(0, anchor.top - gap * 2)
  const desired = Math.min(320, (popup.value?.scrollHeight || 318) + 2)
  const flip = below < desired && above > below
  const height = Math.min(desired, flip ? above : below)
  const width = Math.max(0, Math.min(Math.max(anchor.width, 224), window.innerWidth - gap * 2))
  style.value = {
    top: `${flip ? anchor.top - gap - height : anchor.bottom + gap}px`,
    left: `${Math.max(gap, Math.min(anchor.left, window.innerWidth - width - gap))}px`,
    width: `${width}px`,
    maxHeight: `${height}px`,
  }
}

function outside(event: PointerEvent) {
  const target = event.target
  if (target instanceof Node && !trigger.value?.contains(target) && !popup.value?.contains(target)) close()
}

function detach() {
  document.removeEventListener('pointerdown', outside)
  window.removeEventListener('resize', position)
  document.removeEventListener('scroll', position, true)
}

function close() {
  open.value = false
  detach()
}

function revealActive() {
  void nextTick(() => popup.value?.querySelector<HTMLElement>('[data-active="true"]')?.scrollIntoView?.({ block: 'nearest' }))
}

async function show() {
  if (props.disabled || !enabled.value.length) return
  if (open.value) {
    close()
    return
  }
  active.value = enabled.value.find(index => props.options[index]?.value === model.value) ?? enabled.value[0]!
  open.value = true
  await nextTick()
  if (!open.value) return
  position()
  revealActive()
  document.addEventListener('pointerdown', outside)
  window.addEventListener('resize', position)
  document.addEventListener('scroll', position, true)
}

function choose(index: number) {
  const option = props.options[index]
  if (!option || option.disabled || props.disabled) return
  model.value = option.value
  close()
  trigger.value?.focus()
}

function keyboard(event: KeyboardEvent) {
  if (event.key === 'Escape' && open.value) {
    event.preventDefault()
    close()
  } else if (event.key === 'Tab') {
    close()
  } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault()
    if (!open.value) {
      void show()
      return
    }
    const items = enabled.value
    if (!items.length) return
    const index = items.indexOf(active.value)
    active.value = items[(index + (event.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]!
    revealActive()
  } else if (open.value && (event.key === 'Home' || event.key === 'End')) {
    event.preventDefault()
    active.value = enabled.value[event.key === 'Home' ? 0 : enabled.value.length - 1] ?? -1
    revealActive()
  } else if (open.value && (event.key === 'Enter' || event.key === ' ')) {
    event.preventDefault()
    choose(active.value)
  } else if (open.value && event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
    const index = enabled.value.find(index => props.options[index]?.label.toLocaleLowerCase().startsWith(event.key.toLocaleLowerCase()))
    if (index !== undefined) {
      active.value = index
      revealActive()
    }
  }
}

watch(() => props.disabled, disabled => { if (disabled) close() })
onBeforeUnmount(close)
</script>

<template>
  <div :class="$style.select">
    <button
      :id="id" ref="trigger" type="button" role="combobox" :class="[$style.trigger, { [$style.pill]: variant === 'pill' }]"
      :aria-label="label" aria-haspopup="listbox" :aria-expanded="open" :aria-controls="open ? listId : undefined"
      :aria-activedescendant="open && active >= 0 ? `${listId}-${active}` : undefined"
      :disabled="disabled" @click="show" @keydown="keyboard" @blur="close"
    >
      <span>{{ selected?.label ?? model }}</span>
      <ChevronDown :size="18" :class="{ [$style.rotated]: open }" aria-hidden="true" />
    </button>
    <Teleport to="body">
      <div v-if="open" :id="listId" ref="popup" role="listbox" :aria-label="label" :class="$style.popup" :style="style">
        <div
          v-for="(option, index) in options" :id="`${listId}-${index}`" :key="option.value" role="option"
          :aria-selected="option.value === model" :aria-disabled="option.disabled || undefined"
          :data-value="option.value" :data-active="active === index" :class="$style.option"
          @mousedown.prevent @click="choose(index)"
        >
          <span>{{ option.label }}</span>
          <Check v-if="option.value === model" :size="17" aria-hidden="true" />
        </div>
      </div>
    </Teleport>
  </div>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.select {
  min-inline-size: 0;
}

.trigger {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
  inline-size: 100%;
  min-block-size: var(--control-size);
  padding: var(--space-sm) var(--space-md);
  border: var(--border-width) solid var(--ag-control-border, var(--color-border));
  border-radius: var(--radius-control);
  background: var(--ag-control-fill, var(--color-field));
  color: var(--color-text-primary);

  @include type.text-inherit;
  @include type.text-align-start;

  cursor: pointer;
  transition: background 120ms ease, border-color 120ms ease;
}

.pill {
  min-block-size: var(--control-size-compact);
  padding: var(--space-xs) var(--space-sm);
  border-radius: var(--radius-pill);
  background: var(--ag-control-fill, var(--color-field));

  @include type.text-style(secondary);
}

.trigger.pill span {
  white-space: nowrap;
  overflow-wrap: normal;
}

.pill svg {
  inline-size: 1rem;
}

.trigger:hover:enabled {
  background: var(--ag-control-hover, var(--color-hover));
}

.trigger:focus, .trigger[aria-expanded='true'] {
  border-color: var(--color-focus);
  box-shadow: var(--ag-focus-ring, none);
  outline: none;
}

.trigger:disabled {
  opacity: 0.6;
  cursor: default;
}

.trigger span, .option span {
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.trigger svg, .option svg {
  flex: none;
}

.trigger svg {
  color: var(--color-text-secondary);
  transition: transform 120ms ease;
}

.option svg {
  color: var(--color-accent);
}

.rotated {
  transform: rotate(180deg);
}

.popup {
  position: fixed;
  z-index: 40;
  box-sizing: border-box;
  display: grid;
  gap: var(--space-xs);
  overflow: auto;
  overscroll-behavior: contain;
  padding: var(--space-xs);
  border: var(--border-width) solid var(--ag-control-border, var(--color-border));
  border-radius: var(--ag-popup-radius, var(--radius-control));
  background: var(--ag-popup-fill, var(--color-elevated));
  color: var(--color-text-primary);
  box-shadow: var(--panel-shadow);

  @include type.text-style(secondary);

  animation: floating-enter var(--motion-duration-fast) var(--motion-ease) both;
}

.option {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
  min-block-size: 2.5rem;
  padding: var(--space-sm) var(--space-md);
  border-radius: var(--radius-control);
  cursor: pointer;
}

.option[aria-selected='true'] {
  background: var(--color-selected);
  color: var(--color-accent);
}

.option:not([aria-disabled='true']):hover, .option[data-active='true']:not([aria-selected='true']) {
  background: var(--color-hover);
}

.option[data-active='true'] {
  box-shadow: inset 0 0 0 1px var(--color-focus);
}

.option[aria-disabled='true'] {
  color: var(--color-text-muted);
  cursor: default;
}

@media (prefers-reduced-motion: reduce) {
  .trigger, .trigger svg {
    transition: none;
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
  .popup {
    animation: none;
  }
}
</style>
