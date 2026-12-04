<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Playlist, PlaylistItem } from '../../../shared/platform'
import { ChevronDown, ChevronUp, X } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { movePlaylistItem, readPlaylistItems, removePlaylistItem } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ playlistId: string }>()
const emit = defineEmits<{ expired: []; refreshed: [playlist: Playlist] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<PlaylistItem[]>([])
const cursor = ref<string | null>(null)
const cached = ref(false)
const changesPending = ref(false)
const version = ref<number | null>(null)
const loading = ref(false)
const error = ref<keyof Messages>()
const editError = ref<keyof Messages>()
const editing = ref(false)
const editDisabled = computed(() => loading.value || editing.value || Boolean(error.value))
const pending = new Map<string, { key: string, version: number }>()
let disposed = false

async function load(reset = false, minItems = 0) {
  if (loading.value) return
  loading.value = true
  error.value = undefined
  try {
    let page = await readPlaylistItems(props.playlistId, reset ? null : version.value, reset ? null : cursor.value)
    const loaded = [...page.items]
    while (loaded.length < minItems && page.next_cursor) {
      if (disposed) return
      page = await readPlaylistItems(props.playlistId, page.playlist.revision, page.next_cursor)
      loaded.push(...page.items)
    }
    if (disposed) return
    items.value = reset ? loaded : [...items.value, ...loaded]
    cursor.value = page.next_cursor
    cached.value = page.cached === true
    changesPending.value = Boolean(page.playlist.pending_removals || page.playlist.pending_insertions)
    version.value = page.playlist.revision
    emit('refreshed', page.playlist)
  } catch (reason) {
    if (disposed) return
    error.value = reason === 'SYNC_CONFLICT' ? 'playlistChanged' : 'playlistLoadError'
    if (reason === 'AUTH_SESSION_EXPIRED') emit('expired')
  } finally {
    loading.value = false
  }
}

function move(index: number, direction: -1 | 1) {
  const item = items.value[index]
  const neighbor = items.value[index + direction]
  if (!item || !neighbor) return
  const anchor = direction === -1 ? items.value[index - 2]?.id ?? null : neighbor.id
  void edit(item.id, anchor)
}

// An omitted anchor means remove. A null anchor moves the position to the start.
async function edit(itemId: string, anchor?: string | null) {
  if (editDisabled.value || version.value === null || (cached.value && anchor !== undefined)) return
  const removing = anchor === undefined
  const editId = JSON.stringify([removing ? 'remove' : 'move', itemId, anchor])
  const operation = pending.get(editId) ?? { key: crypto.randomUUID(), version: version.value }
  pending.set(editId, operation)
  editing.value = true
  editError.value = undefined
  try {
    const playlist = removing
      ? await removePlaylistItem(props.playlistId, operation.key, itemId, operation.version, cached.value)
      : await movePlaylistItem(props.playlistId, operation.key, itemId, anchor, operation.version)
    if (disposed) return
    pending.delete(editId)
    if (removing) items.value = items.value.filter(item => item.id !== itemId)
    changesPending.value = Boolean(playlist.pending_removals || playlist.pending_insertions)
    emit('refreshed', playlist)
    await load(true, items.value.length)
  } catch (reason) {
    if (disposed) return
    if (reason === 'SYNC_CONFLICT') {
      pending.delete(editId)
      editError.value = 'playlistChanged'
      await load(true, items.value.length)
    } else {
      editError.value = removing ? 'playlistRemoveError' : 'playlistMoveError'
      if (reason === 'AUTH_SESSION_EXPIRED') emit('expired')
    }
  } finally {
    editing.value = false
  }
}

onMounted(() => { void load(true) })
onUnmounted(() => { disposed = true })
</script>

<template>
  <section :class="$style.tracks" :aria-busy="loading || editing" :aria-label="t('playlistContents')">
    <p v-if="cached" role="status">
      {{ t('playlistCached') }}
    </p>
    <p v-if="changesPending" role="status">
      {{ t('playlistChangesPending') }}
    </p>
    <ol v-if="items.length">
      <li v-for="(item, index) in items" :key="item.id">
        <CatalogRow v-if="item.recording" :entry="{ kind: 'recording', recording: item.recording }" />
        <p v-else>
          {{ t('playlistTrackUnavailable') }}
        </p>
        <div :class="$style.actions">
          <UiButton
            v-if="!cached"
            variant="ghost" :disabled="editDisabled || index === 0"
            :aria-label="t('playlistMoveUp', { title: item.recording?.title ?? t('playlistTrackUnavailable') })"
            @click="move(index, -1)"
          >
            <ChevronUp :size="18" aria-hidden="true" />
          </UiButton>
          <UiButton
            v-if="!cached"
            variant="ghost" :disabled="editDisabled || index === items.length - 1"
            :aria-label="t('playlistMoveDown', { title: item.recording?.title ?? t('playlistTrackUnavailable') })"
            @click="move(index, 1)"
          >
            <ChevronDown :size="18" aria-hidden="true" />
          </UiButton>
          <UiButton
            variant="ghost" :disabled="editDisabled || item.pending_insertion"
            :aria-label="t('playlistRemoveTrack', { title: item.recording?.title ?? t('playlistTrackUnavailable') })"
            @click="edit(item.id)"
          >
            <X :size="18" aria-hidden="true" />
          </UiButton>
        </div>
      </li>
    </ol>
    <p v-else-if="!loading && !error">
      {{ t('playlistEmpty') }}
    </p>
    <p v-if="loading" role="status">
      {{ t('playlistLoading') }}
    </p>
    <p v-if="error" role="alert">
      {{ t(error) }}
    </p>
    <p v-if="editError" role="alert">
      {{ t(editError) }}
    </p>
    <UiButton v-if="cursor || error" variant="ghost" :disabled="loading || editing" @click="load(Boolean(error))">
      {{ t(error ? 'authRetry' : 'catalogMore') }}
    </UiButton>
    <UiButton v-if="cached && !error" variant="ghost" :disabled="loading || editing" @click="load(true)">
      {{ t('playlistReload') }}
    </UiButton>
  </section>
</template>

<style module lang="scss">
.tracks {
  padding: clamp(1rem, 3vw, 2rem);
}

.actions {
  display: flex;
}

:where(.tracks) ol {
  list-style: none;
  padding: 0;
  margin: 0;
}

:where(.tracks) li {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-sm);
}

:where(.tracks) li + li {
  border-block-start: 1px solid var(--color-panel-border);
}

:where(.tracks) p {
  color: var(--color-text-secondary);
}
</style>
