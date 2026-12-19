<script setup lang="ts" generic="Source extends string">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ArrowDown, ArrowUp } from '@lucide/vue'
import { nextTick } from 'vue'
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
  move: [source: Source, direction: -1 | 1]
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

async function move(event: MouseEvent, source: Source, direction: -1 | 1) {
  const button = event.currentTarget as HTMLButtonElement
  const toggle = button.closest('li')?.querySelector<HTMLButtonElement>('[role="switch"]')
  const hadFocus = button === document.activeElement
  emit('move', source, direction)
  await nextTick()
  if (hadFocus && (button.disabled || document.activeElement === document.body)) {
    (button.disabled ? toggle : button)?.focus()
  }
}

function moveLabel(direction: 'up' | 'down', name: string) {
  return t(`sources.${direction}`, {
    source: name,
    mode: props.label,
  })
}
</script>

<template>
  <section :class="$style.list" :aria-labelledby="`${prefix === 'source' ? 'sources' : prefix}-${action}-title`">
    <component :is="heading ?? 'h3'" :id="`${prefix === 'source' ? 'sources' : prefix}-${action}-title`">
      <slot name="icon" />
      {{ label }}
    </component>
    <ol v-if="rows.length" role="list">
      <li v-for="({ source, name, enabled, note }, index) in rows" :key="source">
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
        <div :class="$style.reorder">
          <UiIconButton
            :id="`${prefix}-${source}-${action}-up`" :label="moveLabel('up', name)"
            :disabled="disabled || index === 0" compact @click="move($event, source, -1)"
          >
            <ArrowUp :size="16" aria-hidden="true" />
          </UiIconButton>
          <UiIconButton
            :id="`${prefix}-${source}-${action}-down`" :label="moveLabel('down', name)"
            :disabled="disabled || index === rows.length - 1" compact @click="move($event, source, 1)"
          >
            <ArrowDown :size="16" aria-hidden="true" />
          </UiIconButton>
        </div>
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

.reorder {
  display: flex;
}
</style>
