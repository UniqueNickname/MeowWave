<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LikeConflict } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readLikeConflicts, resolveLike } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ refreshKey: number; disabled: boolean }>()
const emit = defineEmits<{ confirmed: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const conflicts = ref<LikeConflict[]>([])
const resolving = ref(false)
const failed = ref(false)
let query = 0

async function load() {
  const request = ++query
  try {
    const result = await readLikeConflicts()
    if (request === query) {
      conflicts.value = result
      failed.value = false
    }
  } catch {
    if (request === query) failed.value = true
  }
}

async function resolve(recordingId: string, revision: number | null) {
  if (resolving.value || props.disabled) return
  resolving.value = true
  failed.value = false
  try {
    await resolveLike(recordingId, revision)
    if (revision !== null && navigator.onLine) emit('confirmed')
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
  <section v-if="conflicts.length || failed" aria-labelledby="like-conflicts-heading">
    <h3 id="like-conflicts-heading">
      {{ t('syncReviewLikes') }}
    </h3>
    <ul v-if="conflicts.length" :class="$style.list">
      <li v-for="conflict in conflicts" :key="conflict.recording_id">
        <p>{{ conflict.title ?? conflict.recording_id }}</p>
        <p v-if="conflict.current_revision !== null">
          {{ t(conflict.current_active ? 'likeServerActive' : 'likeServerInactive') }}
        </p>
        <div :class="$style.actions">
          <UiButton
            v-if="conflict.current_revision !== null" :disabled="disabled || resolving"
            @click="resolve(conflict.recording_id, conflict.current_revision)"
          >
            {{ t(conflict.active ? 'likeConfirm' : 'likeConfirmRemoval') }}
          </UiButton>
          <UiButton variant="ghost" :disabled="disabled || resolving" @click="resolve(conflict.recording_id, null)">
            {{ t('likeKeepServer') }}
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
.list {
  display: grid;
  gap: var(--space-md);
  list-style: none;
  padding: 0;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
