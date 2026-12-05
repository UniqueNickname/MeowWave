<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { PlaylistRemovalConflict } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readPlaylistRemovalConflicts, resolvePlaylistRemoval } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ refreshKey: number; disabled: boolean }>()
const emit = defineEmits<{ confirmed: []; deletionResolved: [action: 'discard' | 'retry'] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const conflicts = ref<PlaylistRemovalConflict[]>([])
const resolving = ref(false)
const failed = ref(false)
let query = 0

async function load() {
  const request = ++query
  try {
    const result = await readPlaylistRemovalConflicts()
    if (request === query) {
      conflicts.value = result
      failed.value = false
    }
  } catch {
    if (request === query) failed.value = true
  }
}

async function resolve(conflict: PlaylistRemovalConflict, revision: number | null) {
  if (resolving.value || props.disabled) return
  resolving.value = true
  failed.value = false
  try {
    await resolvePlaylistRemoval(conflict.op_id, revision)
    if (conflict.action === 'delete') emit('deletionResolved', revision === null ? 'discard' : 'retry')
    else if (revision !== null) emit('confirmed')
    await load()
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
  <section v-if="conflicts.length || failed" :class="$style.review" aria-labelledby="playlist-conflicts-heading">
    <h3 id="playlist-conflicts-heading">
      {{ t('syncReviewPlaylistChanges') }}
    </h3>
    <ul v-if="conflicts.length" :class="$style.conflicts">
      <li v-for="conflict in conflicts" :key="conflict.op_id">
        <p>
          {{ conflict.playlist_title ?? conflict.playlist_id }}<template v-if="conflict.action !== 'delete'">
            · {{ conflict.track_title ?? conflict.item_id }}
          </template>
        </p>
        <p v-if="conflict.action === 'insert'" :class="$style.muted">
          {{ t('syncInsertionConflict') }}
        </p>
        <p v-else-if="conflict.action === 'move'" :class="$style.muted">
          {{ t('syncMoveConflict') }}
        </p>
        <p v-else-if="conflict.current_revision !== null" :class="$style.muted">
          {{ t('syncCurrentRevision', { version: conflict.current_revision }) }}
        </p>
        <p v-else-if="conflict.action === 'delete'" :class="$style.muted">
          {{ t('syncPlaylistDeletionNeedsFreshCopy') }}
        </p>
        <div :class="$style.actions">
          <UiButton
            v-if="(conflict.action === 'remove' || conflict.action === 'delete') && conflict.current_revision !== null"
            :disabled="disabled || resolving"
            @click="resolve(conflict, conflict.current_revision)"
          >
            {{ t(conflict.action === 'delete' ? 'syncConfirmPlaylistDeletion' : 'syncConfirmRemoval') }}
          </UiButton>
          <UiButton variant="ghost" :disabled="disabled || resolving" @click="resolve(conflict, null)">
            {{ t(conflict.action === 'delete' ? 'syncCancelPlaylistDeletion' : conflict.action === 'insert' ? 'syncCancelInsertion' : conflict.action === 'move' ? 'syncCancelMove' : 'syncCancelRemoval') }}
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
