<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidConflict, AndroidConflictStream } from '../../../shared/platform'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount } from '../../../shared/platform'
import { UiButton, UiDisclosure } from '../../../shared/ui'

const props = defineProps<{ refresh: () => Promise<void> }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const conflicts = ref<AndroidConflict[]>()
const selected = ref<{ id: string, action: 'retry' | 'discard' }>()
const busy = ref(false)
const failed = ref(false)

function stream(entry: AndroidConflict): AndroidConflictStream {
  if (entry.kind === 'like' || entry.kind === 'save_album' || entry.kind === 'follow_artist') return entry.kind
  return 'playlist'
}

function title(entry: AndroidConflict) {
  const title = entry.operation.payload.title ?? entry.receipt.current?.title
  return typeof title === 'string' ? title : t(`androidAccount.conflictKind.${stream(entry)}`)
}

async function load() {
  if (busy.value) return
  busy.value = true
  failed.value = false
  try {
    conflicts.value = (await androidAccount.conflicts()).items
    selected.value = undefined
  } catch {
    failed.value = true
  } finally { busy.value = false }
}

async function resolve(entry: AndroidConflict) {
  if (busy.value || selected.value?.id !== entry.operation.op_id) return
  busy.value = true
  failed.value = false
  try {
    const action = selected.value.action
    if (action === 'retry') await androidAccount.retryConflict(stream(entry), entry.entity_id)
    else await androidAccount.discardConflict(stream(entry), entry.entity_id)
    selected.value = undefined
    busy.value = false
    await load()
    await props.refresh()
  } catch {
    failed.value = true
  } finally { busy.value = false }
}
</script>

<template>
  <UiDisclosure :class="$style.card" :label="t('androidAccount.conflicts')">
    <UiButton :disabled="busy" @click="load">
      {{ t('androidAccount.reviewConflicts') }}
    </UiButton>
    <p v-if="failed" role="alert" :class="$style.error">
      {{ t('androidAccount.conflictFailed') }}
    </p>
    <p v-if="conflicts?.length === 0" :class="$style.hint">
      {{ t('androidAccount.noConflicts') }}
    </p>
    <div v-for="entry in conflicts" :key="entry.operation.op_id" :class="$style.entry">
      <strong>{{ title(entry) }}</strong>
      <span :class="$style.hint">{{ t(`androidAccount.conflictKind.${stream(entry)}`) }}</span>
      <template v-if="selected?.id === entry.operation.op_id">
        <p>{{ t(selected.action === 'discard' ? 'androidAccount.confirmDiscard' : entry.kind === 'playlist_create' ? 'androidAccount.confirmRecreate' : 'androidAccount.confirmRetry') }}</p>
        <UiButton :disabled="busy" @click="resolve(entry)">
          {{ t(selected.action === 'retry' ? 'authRetry' : 'androidAccount.discardChanges') }}
        </UiButton>
        <UiButton variant="ghost" :disabled="busy" @click="selected = undefined">
          {{ t('devicePairCancel') }}
        </UiButton>
      </template>
      <template v-else>
        <UiButton :disabled="busy" @click="selected = { id: entry.operation.op_id, action: 'retry' }">
          {{ t(entry.kind === 'playlist_create' ? 'androidAccount.retryAsNew' : 'authRetry') }}
        </UiButton>
        <UiButton variant="ghost" :disabled="busy" @click="selected = { id: entry.operation.op_id, action: 'discard' }">
          {{ t('androidAccount.discardChanges') }}
        </UiButton>
      </template>
    </div>
  </UiDisclosure>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.card {
  border-radius: var(--radius-control);
  background: var(--workspace-surface, var(--color-surface));
  background-image: var(--fill-panel);
}

.card :global(summary), .card :global(button) {
  min-block-size: 48px;
}

.entry {
  display: grid;
  gap: var(--space-sm);
  padding-block: var(--space-sm);
  border-block-end: var(--border-width) solid var(--color-border);
  overflow-wrap: anywhere;
}

.hint {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.error {
  color: var(--color-negative);
}
</style>
