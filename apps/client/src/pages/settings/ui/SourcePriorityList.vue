<script setup lang="ts" generic="Source extends string">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { GripVertical } from '@lucide/vue'
import { computed, nextTick, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton, UiSwitch } from '../../../shared/ui'

const props = defineProps<{
  prefix: string
  action: string
  label: string
  heading?: 'h2' | 'h3'
  rows: readonly { source: Source; name: string; enabled: boolean; note?: string }[]
  disabled: boolean
}>()
const emit = defineEmits<{
  toggle: [source: Source, enabled: boolean]
  move: [source: Source, offset: number]
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

const list = shallowRef<HTMLOListElement>()
const drag = shallowRef<{ pointer: number; source: Source; target: number }>()
const dragIndex = computed(() => props.rows.findIndex(row => row.source === drag.value?.source))

function cancel() {
  drag.value = undefined
}

watch(() => props.disabled, (disabled) => {
  if (disabled) cancel()
})

function start(event: PointerEvent, source: Source, index: number) {
  if (props.disabled || props.rows.length < 2 || drag.value || !event.isPrimary || event.button !== 0) return
  const handle = event.currentTarget as HTMLButtonElement
  handle.setPointerCapture(event.pointerId)
  drag.value = { pointer: event.pointerId, source, target: index }
}

function targetIndex(event: PointerEvent) {
  const row = document.elementFromPoint(event.clientX, event.clientY)?.closest('li')
  if (!row || !list.value || row.parentElement !== list.value) return -1
  return Array.from(list.value.children).indexOf(row)
}

function preview(event: PointerEvent) {
  const active = drag.value
  if (active?.pointer !== event.pointerId) return
  drag.value = { ...active, target: targetIndex(event) }
}

async function move(event: Event, source: Source, from: number, to: number) {
  if (props.disabled || from < 0 || to < 0 || to >= props.rows.length || from === to) return
  const handle = event.currentTarget as HTMLButtonElement
  const hadFocus = handle === document.activeElement
  emit('move', source, to - from)
  await nextTick()
  if (hadFocus && document.activeElement === document.body) handle.focus({ preventScroll: true })
}

function drop(event: PointerEvent) {
  const active = drag.value
  if (active?.pointer !== event.pointerId) return
  const from = dragIndex.value
  const to = targetIndex(event)
  cancel()
  void move(event, active.source, from, to)
}

function onKey(event: KeyboardEvent, source: Source, index: number) {
  if (event.key === 'Escape' && drag.value) {
    event.preventDefault()
    event.stopPropagation()
    cancel()
    return
  }
  if (drag.value || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
  const to = ({
    ArrowUp: index - 1,
    ArrowDown: index + 1,
    Home: 0,
    End: props.rows.length - 1,
  } as Record<string, number | undefined>)[event.key]
  if (to === undefined) return
  event.preventDefault()
  void move(event, source, index, to)
}
</script>

<template>
  <section :data-priority-operation="action" :class="$style.list" :aria-labelledby="`${prefix === 'source' ? 'sources' : prefix}-${action}-title`">
    <component :is="heading ?? 'h3'" :id="`${prefix === 'source' ? 'sources' : prefix}-${action}-title`">
      <slot name="icon" />
      {{ label }}
    </component>
    <ol v-if="rows.length" ref="list" role="list">
      <li
        v-for="({ source, name, enabled, note }, index) in rows" :key="source"
        :class="{
          [$style.dragging]: drag?.source === source,
          [$style['drop-before']]: drag?.target === index && index < dragIndex,
          [$style['drop-after']]: drag?.target === index && index > dragIndex,
        }"
      >
        <span :class="$style.rank" :aria-label="t('sources.position', { position: index + 1 })">{{ index + 1 }}</span>
        <div :class="$style.name">
          <span>{{ name }}</span>
          <span v-if="note" :class="$style.note">{{ note }}</span>
        </div>
        <UiSwitch
          :id="`${prefix}-${source}-${action}`"
          :model-value="enabled"
          :label="`${name}: ${label}`"
          :disabled="disabled"
          @update:model-value="emit('toggle', source, $event)"
        />
        <UiIconButton
          v-if="rows.length > 1" :id="`${prefix}-${source}-${action}-reorder`"
          :class="$style.handle" :label="t('sources.reorder', { source: name })"
          :aria-description="t('sources.reorderKeys')" aria-keyshortcuts="ArrowUp ArrowDown Home End"
          :disabled="disabled" compact
          @pointerdown="start($event, source, index)" @pointermove="preview" @pointerup="drop"
          @pointercancel="cancel" @lostpointercapture="cancel" @blur="cancel"
          @keydown="onKey($event, source, index)"
        >
          <GripVertical :size="22" aria-hidden="true" />
        </UiIconButton>
      </li>
    </ol>
    <p v-else :class="$style.empty">
      {{ t('sources.noAutomatic') }}
    </p>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.list {
  min-inline-size: 0;
  align-self: start;
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-surface);
}

.list :is(h2, h3),
.list li {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-xs) var(--space-sm);
}

.list :is(h2, h3) {
  @include type.text-style(section);

  padding: var(--space-xs);
  margin: 0;
}

.empty {
  margin: var(--space-xs);
  color: var(--color-text-secondary);
}

.list ol {
  padding: 0;
  margin: 0;
  list-style: none;
}

.list li {
  gap: var(--space-xs);
  min-block-size: var(--control-size);
  padding: var(--space-xs);
  border-block-start: var(--border-width) solid var(--color-border);
}

.rank {
  @include type.text-tabular;

  display: grid;
  flex: none;
  place-items: center;
  inline-size: 1.65rem;
  block-size: 1.65rem;
  border-radius: var(--radius-pill);
  background: var(--color-field);
  color: var(--color-text-secondary);
}

.name {
  display: grid;
  min-inline-size: min(100%, 6rem);
  flex: 1;
  overflow-wrap: anywhere;
}

.note {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.handle:enabled {
  cursor: grab;
  touch-action: none;
}

.dragging .handle:enabled {
  cursor: grabbing;
}

.list .dragging {
  background: var(--color-hover);
}

.drop-before {
  box-shadow: inset 0 2px var(--color-focus);
}

.drop-after {
  box-shadow: inset 0 -2px var(--color-focus);
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .list {
    padding: 15px;
    border-radius: 24px;
    background: var(--ag-field-fill);
    border-color: var(--glass-border);
  }

  :global(:root[data-ambient-desktop]) .list[aria-labelledby^='central-source-'] {
    border-radius: var(--radius-panel);
    background: var(--glass-fill);
  }

  :global(:root[data-ambient-desktop]) .list :is(h2, h3) {
    min-block-size: 46px;
    padding: 4px 8px 12px;
    gap: 14px;

    @include type.text-weight(extra-bold);
  }

  :global(:root[data-ambient-desktop]) .list :is(h2, h3) svg {
    inline-size: 22px;
    block-size: 22px;
    color: var(--color-text-secondary);
  }

  :global(:root[data-ambient-desktop]) .list li {
    min-block-size: 44px;
    padding: 0 10px;
    gap: 16px;
    border-block-start-color: var(--glass-border);

    @include type.text-style(body);
  }

  :global(:root[data-ambient-desktop]) .rank {
    inline-size: 22px;
    background: transparent;

    @include type.text-style(secondary);
  }

  :global(:root[data-ambient-desktop]) .name {
    min-inline-size: 0;
  }

  :global(:root[data-ambient-desktop]) .handle {
    inline-size: 24px;
    block-size: 32px;
  }
}
</style>
