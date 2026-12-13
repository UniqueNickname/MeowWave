<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { PlaylistRenameConflict } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readPlaylistRenameConflicts, resolvePlaylistRename } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ refreshKey: number; disabled: boolean }>()
const emit = defineEmits<{ resolved: [action: 'discard' | 'retry'] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const conflicts = ref<PlaylistRenameConflict[]>([])
const resolving = ref(false)
const failed = ref(false)
let query = 0

async function load() {
  const request = ++query
  try {
    const result = await readPlaylistRenameConflicts()
    if (request === query) {
      conflicts.value = result
      failed.value = false
    }
  } catch {
    if (request === query) failed.value = true
  }
}

async function resolve(conflict: PlaylistRenameConflict, action: 'discard' | 'retry') {
  if (resolving.value || props.disabled) return
  resolving.value = true
  try {
    await resolvePlaylistRename(conflict, action)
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
  <section v-if="conflicts.length || failed" :class="$style.review" aria-labelledby="playlist-rename-conflicts-heading">
    <h3 id="playlist-rename-conflicts-heading">
      {{ t('syncReviewPlaylistRenames') }}
    </h3>
    <ul v-if="conflicts.length" :class="$style.conflicts">
      <li v-for="conflict in conflicts" :key="conflict.op_id">
        <p v-if="conflict.title !== null">
          {{ t('syncPlaylistLocalTitle', { title: conflict.title }) }}
        </p>
        <p v-if="conflict.server_title !== null" :class="$style.muted">
          {{ t('syncPlaylistServerCopy', { title: conflict.server_title }) }}
        </p>
        <p v-if="conflict.description !== null" :class="$style.description">
          {{ t('syncPlaylistLocalDescription', { description: conflict.description || t('playlistNoDescription') }) }}
        </p>
        <p v-if="conflict.description !== null && conflict.current_revision !== null" :class="[$style.muted, $style.description]">
          {{ t('syncPlaylistServerDescription', { description: conflict.server_description || t('playlistNoDescription') }) }}
        </p>
        <p v-if="conflict.cover">
          {{ t('playlistCover') }}: {{ t(conflict.cover === 'auto' ? 'playlistCoverDefault' : 'playlistCoverTrack') }}
        </p>
        <p v-if="conflict.can_retry" :class="$style.muted">
          {{ t('syncCurrentRevision', { version: conflict.current_revision }) }}
        </p>
        <p v-if="!conflict.can_retry" :class="$style.muted">
          {{ t('syncPlaylistRenameNeedsFreshCopy') }}
        </p>
        <div :class="$style.actions">
          <UiButton v-if="conflict.can_retry" data-action="retry" :disabled="disabled || resolving" @click="resolve(conflict, 'retry')">
            {{ t('syncRetryPlaylistRename') }}
          </UiButton>
          <UiButton data-action="discard" variant="ghost" :disabled="disabled || resolving" @click="resolve(conflict, 'discard')">
            {{ t('syncDiscardPlaylistRename') }}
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

.description {
  white-space: pre-wrap;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
