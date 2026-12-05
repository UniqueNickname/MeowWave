<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { PlaylistCreationConflict } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readPlaylistCreationConflicts, resolvePlaylistCreation } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ refreshKey: number; disabled: boolean }>()
const emit = defineEmits<{ resolved: [action: 'discard' | 'retry'] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const conflicts = ref<PlaylistCreationConflict[]>([])
const resolving = ref(false)
const failed = ref(false)
let query = 0

async function load() {
  const request = ++query
  try {
    const result = await readPlaylistCreationConflicts()
    if (request === query) {
      conflicts.value = result
      failed.value = false
    }
  } catch {
    if (request === query) failed.value = true
  }
}

async function resolve(id: string, action: 'discard' | 'retry') {
  if (resolving.value || props.disabled) return
  resolving.value = true
  try {
    await resolvePlaylistCreation(id, action)
    await load()
    emit('resolved', action)
  } catch {
    await load()
    failed.value = true
  } finally {
    resolving.value = false
  }
}

watch(() => props.refreshKey, load, { immediate: true })
</script>

<template>
  <section v-if="conflicts.length || failed" :class="$style.review" aria-labelledby="playlist-creation-conflicts-heading">
    <h3 id="playlist-creation-conflicts-heading">
      {{ t('syncReviewPlaylistCreations') }}
    </h3>
    <ul v-if="conflicts.length" :class="$style.conflicts">
      <li v-for="conflict in conflicts" :key="conflict.op_id">
        <p>{{ conflict.title }}</p>
        <p v-if="conflict.server_title" :class="$style.muted">
          {{ t('syncPlaylistServerCopy', { title: conflict.server_title }) }}
        </p>
        <div :class="$style.actions">
          <UiButton data-action="retry" :disabled="disabled || resolving" @click="resolve(conflict.op_id, 'retry')">
            {{ t('syncRetryPlaylistCreation') }}
          </UiButton>
          <UiButton data-action="discard" variant="ghost" :disabled="disabled || resolving" @click="resolve(conflict.op_id, 'discard')">
            {{ t('syncDiscardPlaylistCreation') }}
          </UiButton>
        </div>
      </li>
    </ul>
    <p v-if="failed" role="alert">
      {{ t('syncReviewFailed') }}
    </p>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.review h3 {
  @include type.text-style(section);
}

.conflicts {
  display: grid;
  gap: var(--space-md);
  list-style: none;
  padding: 0;
  overflow-wrap: anywhere;
}

.muted {
  color: var(--color-text-secondary);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
