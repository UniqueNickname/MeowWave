<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AlbumEdition, AlbumGroup, AlbumState } from '../../../shared/platform'
import type { AlbumEditorTarget } from '../model/useAlbumEditor'
import { Disc3, ImagePlus, Trash2 } from '@lucide/vue'
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure, UiField, UiIconButton, UiModal, UiSkeleton } from '../../../shared/ui'
import { useAlbumEditor } from '../model/useAlbumEditor'
import AlbumCatalogPicker from './AlbumCatalogPicker.vue'
import CatalogArtistEditor from './CatalogArtistEditor.vue'

const props = defineProps<{ target: AlbumEditorTarget }>()
const emit = defineEmits<{ close: []; artwork: []; nextEdition: [id: string]; saved: [value: AlbumState<AlbumEdition>] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const modal = ref<InstanceType<typeof UiModal>>()
const addingArtist = ref(false)
const { form, group, edition, loading, busy, issue, disabled, ready, dirty, selectedRecordingTitles, addArtist, addTrack, load, save } =
  useAlbumEditor(props.target, value => emit('saved', value))
const caption = computed(() => t(props.target.newEdition ? 'albumEditor.newEdition' : props.target.id ? 'albumEditor.edit' : 'albumEditor.create'))
const types: AlbumGroup['release_type'][] = ['album', 'ep', 'single', 'compilation', 'other']
onMounted(() => { void load() })
</script>

<template>
  <CatalogArtistEditor
    v-if="addingArtist" @close="addingArtist = false"
    @saved="state => { addArtist(state.id, state.entity.display_name || state.entity.name); addingArtist = false }"
    @open-artist="candidate => { addArtist(candidate.id, candidate.display_name || candidate.name); addingArtist = false }"
  />
  <UiModal v-else ref="modal" size="wide" :dismissible="!busy" :aria-label="caption" @close="$emit('close')">
    <div :class="$style.editor">
      <header :class="$style.heading">
        <Disc3 :size="21" aria-hidden="true" />
        <h2>{{ caption }}</h2>
      </header>
      <div v-if="loading" aria-busy="true" :class="$style.stack">
        <UiSkeleton /><UiSkeleton />
      </div>
      <form v-else :class="$style.stack" @submit.prevent="save">
        <template v-if="ready">
          <p v-if="target.newEdition" :class="$style.help">
            {{ t('albumEditor.sameGroup', { title: group?.entity.title }) }}
          </p>
          <UiField id="album-editor-title" v-model="form.title" :label="t('albumEditor.title')" :max-length="300" required :disabled="disabled" />
          <div :class="$style.pair">
            <label v-if="!target.newEdition" :class="$style.select">
              {{ t('albumEditor.type') }}
              <select id="album-editor-type" v-model="form.groupType" :disabled="disabled">
                <option v-for="type in types" :key="type" :value="type">
                  {{ t(`albumEditor.${type}`) }}
                </option>
              </select>
            </label>
            <UiField id="album-editor-date" v-model="form.releaseDate" :label="t('albumEditor.releaseDate')" placeholder="2026 / 2026-02 / 2026-02-14" :max-length="10" :disabled="disabled" />
          </div>
          <UiDisclosure compact :label="t('albumEditor.editionDetails')">
            <div :class="$style.stack">
              <UiField id="album-editor-label" v-model="form.label" :label="t('albumEditor.label')" :max-length="300" :disabled="disabled" />
              <UiField id="album-editor-territory" v-model="form.territory" :label="t('albumEditor.territory')" placeholder="RU, JP, US" :max-length="2" :disabled="disabled" />
              <UiField id="album-editor-aliases" v-model="form.aliases" :label="t('albumEditor.aliases')" :rows="2" :max-length="15050" :disabled="disabled" />
            </div>
          </UiDisclosure>
          <UiDisclosure v-if="!target.newEdition" compact :label="t('albumEditor.group')">
            <div :class="$style.stack">
              <p :class="$style.help">
                {{ t('albumEditor.groupHelp') }}
              </p>
              <UiField id="album-editor-group-title" v-model="form.groupTitle" :label="t('albumEditor.groupTitle')" :placeholder="form.title" :max-length="300" :disabled="disabled" />
              <UiField id="album-editor-first-date" v-model="form.firstDate" :label="t('albumEditor.firstDate')" placeholder="2026 / 2026-02 / 2026-02-14" :max-length="10" :disabled="disabled" />
              <UiField id="album-editor-group-aliases" v-model="form.groupAliases" :label="t('albumEditor.aliases')" :rows="2" :max-length="15050" :disabled="disabled" />
            </div>
          </UiDisclosure>
          <UiDisclosure compact :open="!target.id" :label="t('albumEditor.artists', { count: form.credits.length })">
            <div :class="$style.stack">
              <div v-for="(credit, i) in form.credits" :key="credit.artist_id" :class="$style.credit">
                <UiField :id="`album-credit-${i}`" v-model="credit.credited_name" :label="t('albumEditor.creditedName')" :max-length="300" required :disabled="disabled" />
                <UiField :id="`album-join-${i}`" v-model="credit.joinphrase" :label="t('albumEditor.joinphrase')" :max-length="32" :disabled="disabled" />
                <UiIconButton :label="t('albumEditor.removeArtist', { title: credit.credited_name })" :disabled="disabled" @click="form.credits.splice(i, 1)">
                  <Trash2 :size="16" />
                </UiIconButton>
              </div>
              <AlbumCatalogPicker kind="artist" :disabled="disabled || form.credits.length >= 50" @select="addArtist" />
              <UiButton type="button" variant="ghost" :disabled="disabled || form.credits.length >= 50" @click="addingArtist = true">
                {{ t('artistEditor.create') }}
              </UiButton>
            </div>
          </UiDisclosure>
          <UiDisclosure compact :label="t('albumEditor.tracks', { count: form.tracks.length })">
            <div :class="$style.stack">
              <p :class="$style.help">
                {{ t('albumEditor.trackHelp') }}
              </p>
              <div v-for="(track, i) in form.tracks" :key="i" :class="$style.track">
                <span :title="track.recording_id">{{ selectedRecordingTitles[track.recording_id] || track.recording_id }}</span>
                <label>{{ t('albumEditor.disc') }} <input v-model.number="track.disc" type="number" min="1" max="65535" :disabled="disabled"></label>
                <label>{{ t('albumEditor.position') }} <input v-model.number="track.position" type="number" min="1" max="65535" :disabled="disabled"></label>
                <UiIconButton :label="t('albumEditor.removeTrack')" :disabled="disabled" @click="form.tracks.splice(i, 1)">
                  <Trash2 :size="16" />
                </UiIconButton>
              </div>
              <AlbumCatalogPicker kind="recording" :disabled="disabled || form.tracks.length >= 500" @select="addTrack" />
            </div>
          </UiDisclosure>
          <div v-if="edition && !dirty" :class="$style.actions">
            <UiButton type="button" variant="ghost" :disabled="disabled" @click="$emit('artwork')">
              <ImagePlus :size="16" aria-hidden="true" /> {{ t('catalogArtworkAdmin.edit') }}
            </UiButton>
            <UiButton type="button" variant="ghost" :disabled="disabled" @click="$emit('nextEdition', edition.id)">
              {{ t('albumEditor.newEdition') }}
            </UiButton>
          </div>
          <p v-else :class="$style.help">
            {{ t('albumEditor.artworkHelp') }}
          </p>
        </template>
        <p v-if="issue" role="alert" :class="$style.error">
          {{ t(`albumEditor.${issue}`) }}
        </p>
        <footer :class="$style.actions">
          <UiButton type="button" variant="ghost" :disabled="busy" @click="modal?.dismiss()">
            {{ t('artistEditor.cancel') }}
          </UiButton>
          <UiButton v-if="issue === 'loadFailed' || issue === 'conflict'" type="button" variant="soft" @click="load">
            {{ t('artistEditor.reload') }}
          </UiButton>
          <UiButton v-else-if="ready" type="submit" variant="primary" :disabled="disabled || !form.title.trim()" :aria-busy="busy">
            {{ t('artistEditor.save') }}
          </UiButton>
        </footer>
      </form>
    </div>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.editor, .stack {
  display: grid;
  gap: 12px;
  min-width: 0;
}

.heading, .actions, .credit, .track {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.heading h2 {
  margin: 0;

  @include type.text-heading(section);
}

.actions {
  justify-content: flex-end;
}

.pair {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 190px), 1fr));
  gap: 10px;
}

.credit {
  align-items: end;
}

.credit > :first-child {
  flex: 1 1 10rem;
}

.credit > :nth-child(2) {
  flex: 1 1 6rem;
}

.track > span {
  flex: 1 1 100%;
  overflow-wrap: anywhere;
}

.track label {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}

.track input {
  width: 4.5rem;
  color: inherit;
  background: var(--color-surface);
  border: 1px solid var(--color-border);
  border-radius: 6px;
  padding: 5px;
}

.select {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
  @include type.text-weight(semibold);
}

.select select {
  min-block-size: var(--control-size);
  padding-inline: var(--space-md);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);

  @include type.text-inherit;
}

.help, .error {
  margin: 0;
  color: var(--color-text-secondary);
  overflow-wrap: anywhere;

  @include type.text-style(secondary);
}

.error {
  color: var(--color-danger-text, var(--color-error));
}
</style>
