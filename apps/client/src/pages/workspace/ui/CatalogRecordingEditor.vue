<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecordingAdminState, RecordingPosition } from '../../../shared/platform'
import type { RecordingEditorTarget } from '../model/useRecordingEditor'
import { ArrowDown, ArrowUp, Music2, Trash2 } from '@lucide/vue'
import { computed, onMounted, onScopeDispose, ref, shallowRef } from 'vue'
import { useI18n } from 'vue-i18n'
import { artworkFileLimit, invalidateArtworkChoice, readArtworkOptions, readArtworkUpload, uploadArtwork } from '../../../shared/platform'
import { UiButton, UiDisclosure, UiField, UiFileUpload, UiIconButton, UiModal, UiSkeleton } from '../../../shared/ui'
import { useRecordingEditor } from '../model/useRecordingEditor'
import AlbumCatalogPicker from './AlbumCatalogPicker.vue'
import CatalogArtistEditor from './CatalogArtistEditor.vue'

const props = defineProps<{ target: RecordingEditorTarget }>()
const emit = defineEmits<{ close: []; saved: [id: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const modal = ref<InstanceType<typeof UiModal>>()
const addingArtist = ref(false)
const coverInput = ref<HTMLInputElement>()
const stagedCover = shallowRef<File>()
const persisted = ref<RecordingAdminState>()
const uploading = ref(false)
const coverIssue = ref<'invalidFile' | 'uploadError'>()
let alive = true
onScopeDispose(() => { alive = false })

function takeCover(files: File[]) {
  const file = files[0]
  if (files.length !== 1 || !file || file.size < 1 || file.size > artworkFileLimit || !['image/png', 'image/jpeg', 'image/webp'].includes(file.type)) {
    coverIssue.value = 'invalidFile'
    return
  }
  coverIssue.value = undefined
  stagedCover.value = file
}
function chosenImage(event: Event) {
  const input = event.target as HTMLInputElement
  if (input.files?.length) takeCover(Array.from(input.files))
  input.value = ''
}

async function uploadCover() {
  const file = stagedCover.value
  const id = persisted.value?.id
  if (!file || !id || uploading.value) return
  uploading.value = true
  coverIssue.value = undefined
  const target = { kind: 'recording' as const, id }
  try {
    const [current, image] = await Promise.all([readArtworkOptions(target), readArtworkUpload(file)])
    if (!alive) return
    await uploadArtwork(target, current.revision, image, crypto.randomUUID())
    if (!alive) return
    invalidateArtworkChoice(target)
    emit('saved', id)
  } catch {
    if (alive) coverIssue.value = 'uploadError'
  } finally {
    uploading.value = false
  }
}

function saved(state: RecordingAdminState) {
  if (!stagedCover.value) {
    emit('saved', state.id)
    return
  }
  persisted.value = state
  void uploadCover()
}

function closeEditor() {
  if (persisted.value) emit('saved', persisted.value.id)
  else emit('close')
}
const caption = computed(() => t(props.target.id ? 'recordingEditor.edit' : 'recordingEditor.create'))
const { form, original, creditNames, loading, busy, ready, issue, review, disabled, load, addCredit, moveCredit, addEdition, addPosition, preview, confirm } =
  useRecordingEditor(props.target, saved)

function location(rows: RecordingPosition[]) {
  return rows.map(r => t('recordingEditor.positionLabel', { disc: r.disc, position: r.position })).join(', ')
    || t('recordingEditor.noPlacement')
}

const duration = computed(() => {
  const ms = original.value?.entity.duration_ms
  if (!ms) return undefined
  const seconds = Math.round(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
})

onMounted(() => { void load() })
</script>

<template>
  <CatalogArtistEditor
    v-if="addingArtist" @close="addingArtist = false"
    @saved="state => { addCredit(state.id, state.entity.display_name || state.entity.name); addingArtist = false }"
    @open-artist="candidate => { addCredit(candidate.id, candidate.display_name || candidate.name); addingArtist = false }"
  />
  <UiModal v-else ref="modal" size="wide" :dismissible="!busy && !uploading" :aria-label="caption" @close="closeEditor">
    <div :class="$style.editor">
      <header :class="$style.heading">
        <Music2 :size="21" aria-hidden="true" />
        <h2>{{ caption }}</h2>
      </header>
      <div v-if="loading" aria-busy="true" :class="$style.editor">
        <UiSkeleton /><UiSkeleton />
      </div>
      <section v-else-if="persisted" :class="$style.editor" :aria-busy="uploading">
        <p :class="$style.help">
          {{ t('recordingEditor.saved') }}
        </p>
        <p v-if="uploading" role="status" :class="$style.help">
          {{ t('recordingEditor.coverUploading') }}
        </p>
        <p v-if="coverIssue" role="alert" :class="$style.error">
          {{ t('recordingEditor.savedCoverFailed') }}
        </p>
        <footer v-if="!uploading" :class="$style.actions">
          <UiButton variant="ghost" @click="closeEditor">
            {{ t('recordingEditor.finishWithoutCover') }}
          </UiButton>
          <UiButton variant="primary" @click="uploadCover">
            {{ t('recordingEditor.retryCover') }}
          </UiButton>
        </footer>
      </section>
      <form v-else :class="$style.editor" @submit.prevent="review ? confirm() : preview()">
        <section v-if="review" :class="$style.editor" :aria-label="t('recordingEditor.review')">
          <strong>{{ t('recordingEditor.review') }}</strong>
          <p :class="$style.help">
            {{ t('recordingEditor.reviewHelp', { title: review.body.recording.title }) }}
          </p>
          <ul v-if="review.changes.length" :class="$style.preview">
            <li v-for="change in review.changes" :key="change.release_id">
              <strong>{{ change.title }}</strong>
              <span>{{ location(change.before) }} → {{ location(change.after) }}</span>
            </li>
          </ul>
          <p v-else :class="$style.help">
            {{ t('recordingEditor.metadataOnly') }}
          </p>
        </section>
        <template v-else-if="ready">
          <UiField id="recording-editor-title" v-model="form.title" :label="t('recordingEditor.title')" :max-length="300" required :disabled="disabled" />
          <div :class="$style.pair">
            <UiField id="recording-editor-version" v-model="form.version" :label="t('recordingEditor.version')" placeholder="original / live / remix" :max-length="64" required :disabled="disabled" />
            <label :class="$style.select">
              {{ t('recordingEditor.explicit') }}
              <select v-model="form.explicit" :disabled="disabled">
                <option value="unknown">{{ t('recordingEditor.unknown') }}</option>
                <option value="yes">{{ t('recordingEditor.yes') }}</option>
                <option value="no">{{ t('recordingEditor.no') }}</option>
              </select>
            </label>
          </div>
          <p v-if="duration" :class="$style.help">
            {{ t('recordingEditor.duration', { duration }) }}
          </p>
          <UiField v-else id="recording-editor-duration" v-model="form.duration" :label="t('recordingEditor.expectedDuration')" placeholder="3:24" :max-length="12" :disabled="disabled" />
          <p v-if="!duration" :class="$style.help">
            {{ t('recordingEditor.durationHelp') }}
          </p>
          <UiFileUpload
            :title="t('catalogArtworkAdmin.upload')" :hint="t('recordingEditor.coverHint')" formats="PNG · JPEG · WebP"
            :file-name="stagedCover?.name" :disabled="disabled" @pick="coverInput?.click()" @files="takeCover"
          />
          <input ref="coverInput" hidden type="file" accept="image/png,image/jpeg,image/webp" @change="chosenImage">
          <UiButton v-if="stagedCover" type="button" variant="ghost" :disabled="disabled" @click="stagedCover = undefined">
            {{ t('recordingEditor.removeStagedCover') }}
          </UiButton>
          <p v-if="coverIssue" role="alert" :class="$style.error">
            {{ t(`catalogArtworkAdmin.${coverIssue}`) }}
          </p>
          <UiField id="recording-editor-aliases" v-model="form.aliases" :label="t('albumEditor.aliases')" :max-length="15050" :rows="2" :disabled="disabled" />
          <UiDisclosure compact :open="!target.id" :label="t('albumEditor.artists', { count: form.credits.length })">
            <div v-for="(credit, i) in form.credits" :key="`${credit.artist_id}:${i}`" :class="$style.credit">
              <strong :title="credit.artist_id">{{ creditNames[credit.artist_id] || credit.artist_id }}</strong>
              <UiField :id="`recording-credit-role-${i}`" v-model="credit.role" :label="t('recordingEditor.role')" :max-length="64" required :disabled="disabled" />
              <div :class="$style.controls">
                <UiIconButton compact :label="t('recordingEditor.moveCreditUp', { n: i + 1 })" :disabled="disabled || i === 0" @click="moveCredit(i, -1)">
                  <ArrowUp :size="16" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton compact :label="t('recordingEditor.moveCreditDown', { n: i + 1 })" :disabled="disabled || i === form.credits.length - 1" @click="moveCredit(i, 1)">
                  <ArrowDown :size="16" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton compact :label="t('albumEditor.removeArtist', { title: creditNames[credit.artist_id] || credit.artist_id })" :disabled="disabled" @click="form.credits.splice(i, 1)">
                  <Trash2 :size="16" aria-hidden="true" />
                </UiIconButton>
              </div>
            </div>
            <AlbumCatalogPicker kind="artist" :disabled="disabled || form.credits.length >= 50" @select="addCredit" />
            <UiButton type="button" variant="ghost" :disabled="disabled || form.credits.length >= 50" @click="addingArtist = true">
              {{ t('artistEditor.create') }}
            </UiButton>
          </UiDisclosure>
          <UiDisclosure compact :label="t('recordingEditor.editions')">
            <p :class="$style.help">
              {{ t('recordingEditor.placementHelp') }}
            </p>
            <section v-for="edition in form.placements" :key="edition.release_id" :class="$style.edition" :aria-label="edition.title">
              <strong :title="edition.release_id">{{ edition.title }}</strong>
              <div v-for="(pos, i) in edition.positions" :key="i" :class="$style.position">
                <label>{{ t('albumEditor.disc') }} <input v-model.number="pos.disc" type="number" min="1" max="65535" :disabled="disabled || edition.archived || pos.locked"></label>
                <label>{{ t('albumEditor.position') }} <input v-model.number="pos.position" type="number" min="1" max="65535" :disabled="disabled || edition.archived || pos.locked"></label>
                <UiIconButton :label="t('albumEditor.removeTrack')" :disabled="disabled || edition.archived || pos.locked" compact @click="edition.positions.splice(i, 1)">
                  <Trash2 :size="16" aria-hidden="true" />
                </UiIconButton>
                <small v-if="pos.locked || edition.archived">{{ t('recordingEditor.locked') }}</small>
              </div>
              <UiButton type="button" variant="ghost" :disabled="disabled || edition.archived || edition.positions.length >= 500" @click="addPosition(edition)">
                {{ t('recordingEditor.addPosition') }}
              </UiButton>
            </section>
            <AlbumCatalogPicker kind="release" :disabled="disabled || form.placements.length >= 50" @select="addEdition" />
          </UiDisclosure>
        </template>
        <p v-if="issue" role="alert" :class="$style.error">
          {{ t(`recordingEditor.${issue}`) }}
        </p>
        <footer :class="$style.actions">
          <UiButton type="button" variant="ghost" :disabled="busy" @click="modal?.dismiss()">
            {{ t('artistEditor.cancel') }}
          </UiButton>
          <UiButton v-if="issue === 'conflict' || issue === 'loadFailed'" type="button" :disabled="busy" @click="load">
            {{ t('artistEditor.reload') }}
          </UiButton>
          <UiButton v-if="review" type="button" variant="ghost" :disabled="busy" @click="review = undefined">
            {{ t('recordingEditor.backToEdit') }}
          </UiButton>
          <UiButton v-if="ready && issue !== 'conflict' && issue !== 'forbidden'" type="submit" variant="primary" :disabled="busy || !form.title.trim()" :aria-busy="busy">
            {{ t(review ? 'artistEditor.save' : 'recordingEditor.preview') }}
          </UiButton>
        </footer>
      </form>
    </div>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.editor, .edition {
  display: grid;
  gap: var(--space-sm);
  min-width: 0;
}

.heading, .controls, .actions, .position {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  align-items: center;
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
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 180px), 1fr));
  gap: var(--space-sm);
}

.select {
  display: grid;
  gap: var(--space-xs);
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.select select, .position input {
  min-height: var(--control-size);
  padding-inline: var(--space-sm);
  color: var(--color-text-primary);
  background: var(--color-field);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);

  @include type.text-inherit;
}

.credit {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  gap: var(--space-xs);
  align-items: end;
}

.credit strong {
  grid-column: 1 / -1;
}

.controls {
  justify-content: flex-end;
}

.position label {
  display: inline-flex;
  align-items: center;
  gap: var(--space-xs);
}

.position input {
  width: 4.25rem;
}

.position small {
  flex-basis: 100%;
}

.preview {
  display: grid;
  gap: var(--space-xs);
  margin: 0;
  padding: 0;
  list-style: none;
}

.preview li {
  display: grid;
  gap: var(--space-xs);
  padding: var(--space-sm);
  background: var(--color-surface);
  border-radius: var(--radius-control);
}

.help, .error {
  margin: 0;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.error {
  color: var(--color-danger-text, var(--color-error));
}

.preview, .credit, .edition, .help, .error {
  overflow-wrap: anywhere;
}
</style>
