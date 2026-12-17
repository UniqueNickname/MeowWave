<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { SourceAction, SourcePolicies, SourcePolicyId } from '../../../shared/platform'
import { ArrowDown, ArrowUp, Download, Headphones } from '@lucide/vue'
import { nextTick } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton, UiSwitch } from '../../../shared/ui'
import { choice } from '../model/musicSourceOrder'

const props = defineProps<{
  action: SourceAction
  order: SourcePolicyId[]
  limited: SourcePolicyId[]
  policy: SourcePolicies
  disabled: boolean
}>()
const emit = defineEmits<{
  toggle: [source: SourcePolicyId, enabled: boolean]
  move: [source: SourcePolicyId, direction: -1 | 1]
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

async function move(event: MouseEvent, source: SourcePolicyId, direction: -1 | 1) {
  const button = event.currentTarget as HTMLButtonElement
  const toggle = button.closest('li')?.querySelector<HTMLButtonElement>('[role="switch"]')
  const hadFocus = button === document.activeElement
  emit('move', source, direction)
  await nextTick()
  if (hadFocus && (button.disabled || document.activeElement === document.body)) {
    (button.disabled ? toggle : button)?.focus()
  }
}

function moveLabel(direction: 'up' | 'down', source: SourcePolicyId) {
  return t(`sources.${direction}`, {
    source: t(`sources.names.${source}`),
    mode: t(`sources.actions.${props.action}`),
  })
}
</script>

<template>
  <section :class="$style.list" :aria-labelledby="`sources-${action}-title`">
    <h3 :id="`sources-${action}-title`">
      <component :is="action === 'playback' ? Headphones : Download" :size="18" aria-hidden="true" />
      {{ t(`sources.actions.${action}`) }}
    </h3>
    <ol v-if="order.length" role="list">
      <li v-for="(source, index) in order" :key="source">
        <span :class="$style.rank" :aria-label="t('sources.position', { position: index + 1 })">{{ index + 1 }}</span>
        <div :class="$style.name">
          <span>{{ t(`sources.names.${source}`) }}</span>
          <span v-if="source === 'spotidownloader'" :class="$style.note">{{ t('sources.spotiManual') }}</span>
          <span v-else-if="limited.includes(source)" :class="$style.note">{{ t('sources.limitedLabel') }}</span>
        </div>
        <UiSwitch
          :id="`source-${source}-${action}`"
          :model-value="choice(policy, source, action).enabled"
          :label="`${t(`sources.names.${source}`)}: ${t(`sources.actions.${action}`)}`"
          :disabled="disabled"
          @update:model-value="emit('toggle', source, $event)"
        />
        <div :class="$style.reorder">
          <UiIconButton
            :id="`source-${source}-${action}-up`" :label="moveLabel('up', source)"
            :disabled="disabled || index === 0" compact @click="move($event, source, -1)"
          >
            <ArrowUp :size="16" aria-hidden="true" />
          </UiIconButton>
          <UiIconButton
            :id="`source-${source}-${action}-down`" :label="moveLabel('down', source)"
            :disabled="disabled || index === order.length - 1" compact @click="move($event, source, 1)"
          >
            <ArrowDown :size="16" aria-hidden="true" />
          </UiIconButton>
        </div>
      </li>
    </ol>
    <p v-else>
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

.list h3,
.list li {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-xs) var(--space-sm);
}

.list h3 {
  @include type.text-style(section);

  padding: var(--space-xs);
  margin: 0;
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
