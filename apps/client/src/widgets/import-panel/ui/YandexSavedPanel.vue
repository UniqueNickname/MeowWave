<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { YandexSavedItem } from '../../../shared/platform'
import { Disc3, Users } from '@lucide/vue'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { discoverCatalog, readYandexSaved, setDiscoveryAlbum, setFollowedArtist, updateLibrarySnapshot } from '../../../shared/platform'
import { UiButton, UiPanel, UiSelect } from '../../../shared/ui'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
type Kind = 'albums' | 'artists'
const kind = ref<Kind>('albums')
const items = ref<YandexSavedItem[]>([])
const omitted = ref(0)
const loaded = ref(false)
const busy = ref(false)
const error = ref(false)
const options = ref<Record<string, { value: string; label: string }[]>>({})
const selected = ref<Record<string, string>>({})
const saved = ref<string[]>([])

async function run(action: () => Promise<void>) {
  if (busy.value)
    return
  busy.value = true
  error.value = false
  try {
    await action()
  }
  catch {
    error.value = true
  }
  finally {
    busy.value = false
  }
}

async function load(next: Kind) {
  await run(async () => {
    loaded.value = false
    items.value = []
    options.value = {}
    selected.value = {}
    saved.value = []
    kind.value = next
    const response = await readYandexSaved(next)
    items.value = response.items
    omitted.value = response.omitted
    loaded.value = true
  })
}

async function match(item: YandexSavedItem) {
  await run(async () => {
    const query = [item.artist, item.title].filter(Boolean).join(' ').slice(0, 200)
    const result = await discoverCatalog({ q: query, scope: kind.value === 'albums' ? 'release' : 'artist', offset: 0 })
    options.value[item.id] = kind.value === 'albums'
      ? result.albums.map(album => ({ value: album.id, label: `${album.title} — ${album.artist?.name ?? ''}` }))
      : result.artists.map(artist => ({ value: artist.id, label: artist.name }))
    selected.value[item.id] = ''
  })
}

async function save(item: YandexSavedItem) {
  const id = selected.value[item.id]
  if (!id)
    return
  await run(async () => {
    const result = kind.value === 'albums'
      ? await setDiscoveryAlbum(id, true, crypto.randomUUID())
      : await setFollowedArtist(id, true, item.title, true, crypto.randomUUID())
    if (result.conflict)
      throw new Error('IMPORT_CONFLICT')
    saved.value = [...saved.value, item.id]
    await updateLibrarySnapshot(crypto.randomUUID())
  })
}
</script>

<template>
  <UiPanel :class="$style.panel" aria-labelledby="import-saved-heading">
    <div :class="$style.heading">
      <h2 id="import-saved-heading">
        {{ t('importYandexSavedHeading') }}
      </h2>
      <p>{{ t('importYandexSavedHint') }}</p>
    </div>
    <div :class="$style.actions">
      <UiButton :variant="loaded && kind === 'albums' ? 'primary' : 'soft'" :disabled="busy" @click="load('albums')">
        <Disc3 :size="18" aria-hidden="true" />
        {{ t('importYandexAlbums') }}
      </UiButton>
      <UiButton :variant="loaded && kind === 'artists' ? 'primary' : 'soft'" :disabled="busy" @click="load('artists')">
        <Users :size="18" aria-hidden="true" />
        {{ t('importYandexArtists') }}
      </UiButton>
    </div>
    <template v-if="loaded">
      <p>{{ t('importYandexSavedSummary', { count: items.length, omitted }) }}</p>
      <div :class="$style.list">
        <div v-for="item in items" :key="item.id" :class="$style.panel">
          <strong>{{ item.title }} {{ item.artist ? ` — ${item.artist}` : '' }}</strong>
          <p v-if="saved.includes(item.id)" role="status">
            {{ t('importYandexSaved') }}
          </p>
          <template v-else>
            <UiButton :disabled="busy" @click="match(item)">
              {{ t('importMatch') }}
            </UiButton>
            <p v-if="options[item.id]?.length === 0">
              {{ t('importMatchUnmatched') }}
            </p>
            <template v-else-if="options[item.id]?.length">
              <UiSelect :id="`import-yandex-saved-${item.id}`" :model-value="selected[item.id] ?? ''" :label="t('importChooseMatch')" :disabled="busy" :options="[{ value: '', label: t('importSkip') }, ...(options[item.id] ?? [])]" @update:model-value="selected[item.id] = $event" />
              <UiButton :disabled="busy || !selected[item.id]" @click="save(item)">
                {{ t('importYandexSave') }}
              </UiButton>
            </template>
          </template>
        </div>
      </div>
    </template>
    <p v-if="error" role="alert">
      {{ t('importRequestFailed') }}
    </p>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: grid;
  gap: var(--space-sm);
}

.heading {
  display: grid;
  gap: var(--space-xs);
}

.heading h2, .heading p {
  margin: 0;
}

.heading p {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.list {
  display: grid;
  max-block-size: 30rem;
  gap: var(--space-md);
  overflow: auto;
}
</style>
