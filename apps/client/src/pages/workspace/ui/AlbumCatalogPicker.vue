<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { previewArtistName, readCatalogSearchPage } from '../../../shared/platform'
import { UiButton, UiField } from '../../../shared/ui'

const props = defineProps<{ kind: 'artist' | 'recording' | 'release'; disabled: boolean }>()
defineEmits<{ select: [id: string, title: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const query = ref('')
const items = ref<{ id: string; title: string; info: string }[]>()
const loading = ref(false)
const failed = ref(false)
const truncated = ref(false)
let generation = 0
onScopeDispose(() => { generation++ })

function reset() {
  generation++
  loading.value = false
  failed.value = false
  items.value = undefined
  truncated.value = false
}

async function search() {
  reset()
  const stamp = generation
  const name = query.value.trim()
  if (props.disabled || !name) return
  loading.value = true
  try {
    if (props.kind === 'artist') {
      const result = await previewArtistName(name)
      if (stamp !== generation) return
      items.value = result.items.map(x => ({
        id: x.id, title: x.display_name || x.name,
        info: [x.country, ...x.external_ids.map(source => `${source.provider}: ${source.external_id}`), x.id].filter(Boolean).join(' · '),
      }))
      truncated.value = result.truncated
    } else {
      const result = await readCatalogSearchPage({ kind: 'search', filter: props.kind, query: name }, null)
      if (stamp !== generation) return
      const matches = result.items.flatMap((x) => {
        if (props.kind === 'release' && x.kind === 'release')
          return [{ id: x.release.id, title: x.release.title, info: [...x.release.artists.map(a => a.name), x.release.release_date?.slice(0, 4), x.release.id].filter(Boolean).join(' · ') }]
        if (props.kind === 'recording' && x.kind === 'recording')
          return [{ id: x.recording.id, title: x.recording.title, info: [...x.recording.artists.map(a => a.name), x.recording.version_kind, x.recording.id].filter(Boolean).join(' · ') }]
        return []
      })
      items.value = matches.slice(0, 12)
      truncated.value = matches.length > 12 || Boolean(result.next_cursor)
    }
  } catch {
    if (stamp === generation) failed.value = true
  } finally {
    if (stamp === generation) loading.value = false
  }
}
</script>

<template>
  <div :class="$style.panel">
    <div :class="$style.search">
      <UiField
        :id="`album-picker-${kind}`" v-model="query" :label="t(kind === 'artist' ? 'albumEditor.findArtist' : kind === 'release' ? 'recordingEditor.findEdition' : 'albumEditor.findTrack')"
        :disabled="disabled" :max-length="300" @update:model-value="reset" @keydown.enter.prevent.stop="search"
      />
      <UiButton type="button" variant="soft" :disabled="disabled || loading || !query.trim()" @click="search">
        {{ t('albumEditor.search') }}
      </UiButton>
    </div>
    <p v-if="loading || failed || items?.length === 0 || truncated" role="status">
      {{ t(loading ? 'albumEditor.searching' : failed ? 'albumEditor.searchFailed' : items?.length === 0 ? 'albumEditor.noMatches' : 'albumEditor.refine') }}
    </p>
    <ul v-if="items?.length" :class="$style.results">
      <li v-for="item in items" :key="item.id">
        <UiButton type="button" variant="ghost" :disabled="disabled" @click="$emit('select', item.id, item.title); query = ''; reset()">
          {{ item.title }}
        </UiButton>
        <small>{{ item.info }}</small>
      </li>
    </ul>
  </div>
</template>

<style module lang="scss">
.panel, .results, .results li {
  display: grid;
  gap: 6px;
  min-width: 0;
}

.search {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: end;
}

.search > :first-child {
  flex: 1 1 12rem;
}

.results {
  margin: 0;
  padding: 0;
  list-style: none;
}

.results li {
  justify-items: start;
  padding-block: 4px;
  border-bottom: 1px solid var(--color-border);
}

.results small, .panel p {
  overflow-wrap: anywhere;
  color: var(--color-text-secondary);
  margin: 0;
}
</style>
