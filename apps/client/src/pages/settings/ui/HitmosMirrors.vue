<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ArrowDown, ArrowUp, Plus, Trash2 } from '@lucide/vue'
import { reactive } from 'vue'
import { useI18n } from 'vue-i18n'
import { checkHitmosMirror } from '../../../shared/platform'
import { UiButton, UiIconButton } from '../../../shared/ui'

defineProps<{ hosts: string[]; disabled: boolean }>()
const selected = defineModel<string[]>({ required: true })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const results = reactive(new Map<string, string>())

function move(index: number, offset: number) {
  const next = [...selected.value]
  next.splice(index + offset, 0, ...next.splice(index, 1))
  selected.value = next
}

async function check(host: string) {
  results.set(host, t('hitmosMirrors.pending'))
  const status = await checkHitmosMirror(host).catch(() => null)
  const label = !status ? 'offline' : status < 300 ? 'online' : status < 400 ? 'redirect' : 'offline'
  results.set(host, t(`hitmosMirrors.${label}`) + (status ? ` · HTTP ${status}` : ''))
}
</script>

<template>
  <section id="hitmos-mirrors" :class="$style.panel" aria-labelledby="hitmos-mirrors-title">
    <h2 id="hitmos-mirrors-title">
      {{ t('hitmosMirrors.title') }}
    </h2>
    <p>{{ t(selected.length ? 'hitmosMirrors.help' : 'hitmosMirrors.empty') }}</p>
    <ol>
      <li v-for="(host, index) in selected" :key="host">
        <div>
          <strong>{{ host }}</strong>
          <span role="status">{{ results.get(host) }}</span>
        </div>
        <UiButton :disabled="disabled || results.get(host) === t('hitmosMirrors.pending')" @click="check(host)">
          {{ t('hitmosMirrors.check') }}
        </UiButton>
        <UiIconButton compact :label="`${t('hitmosMirrors.up') } ${ host}`" :disabled="disabled || !index" @click="move(index, -1)">
          <ArrowUp :size="18" />
        </UiIconButton>
        <UiIconButton compact :label="`${t('hitmosMirrors.down') } ${ host}`" :disabled="disabled || index === selected.length - 1" @click="move(index, 1)">
          <ArrowDown :size="18" />
        </UiIconButton>
        <UiIconButton compact :label="`${t('hitmosMirrors.remove') } ${ host}`" :disabled="disabled" @click="selected = selected.filter(value => value !== host)">
          <Trash2 :size="18" />
        </UiIconButton>
      </li>
    </ol>
    <div :class="$style.available">
      <UiButton v-for="host in hosts.filter(value => !selected.includes(value))" :key="host" :disabled="disabled" @click="selected = [...selected, host]">
        <Plus :size="16" />{{ t('hitmosMirrors.add') }} {{ host }}
      </UiButton>
    </div>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  grid-column: 1 / -1;
  min-inline-size: 0;
  padding: var(--space-lg);
  border: 1px solid var(--glass-border);
  border-radius: var(--radius-panel);
  background: var(--glass-fill);
}

.panel h2 {
  @include type.text-style(section);

  margin: 0;
}

.panel p,
.panel span {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.panel ol {
  margin: 0;
  padding: 0;
  list-style: none;
  counter-reset: mirror;
}

.panel li,
.available {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
  padding-block: var(--space-sm);
}

.panel li {
  border-block-start: 1px solid var(--glass-border);
  counter-increment: mirror;
}

.panel li::before {
  content: counter(mirror);
  color: var(--color-text-secondary);
}

.panel li div {
  display: grid;
  flex: 1 1 11rem;
  overflow-wrap: anywhere;
}
</style>
