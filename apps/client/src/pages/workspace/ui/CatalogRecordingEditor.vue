<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecordingAdminState, RecordingPosition } from '../../../shared/platform'
import type { RecordingEditorTarget } from '../model/useRecordingEditor'
import { ArrowDown, ArrowLeft, ArrowUp, Image, Music2, Trash2, X } from '@lucide/vue'
import { computed, nextTick, onMounted, onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure, UiField, UiFileUpload, UiIconButton, UiSkeleton } from '../../../shared/ui'
import { useRecordingCover } from '../model/useRecordingCover'
import { useRecordingEditor } from '../model/useRecordingEditor'
import AlbumCatalogPicker from './AlbumCatalogPicker.vue'
import CatalogArtistEditor from './CatalogArtistEditor.vue'
import RecordingCreditCard from './RecordingCreditCard.vue'

const props = defineProps<{ target: RecordingEditorTarget }>()
const emit = defineEmits<{ close: []; saved: [id: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const addingArtist = ref(false)
const coverInput = ref<HTMLInputElement>()
const coverSection = ref<HTMLElement>()
const heading = ref<HTMLElement>()
const persisted = ref<RecordingAdminState>()
const uploading = ref(false)
const cover = useRecordingCover(props.target.id)
const { image, savedCover, staged, removing, reading, loading: coverLoading, issue: coverIssue, artworkLoadFailed } = cover
let alive = true
onScopeDispose(() => { alive = false })

async function clearCover() {
  cover.clear()
  await nextTick()
  coverSection.value?.querySelector<HTMLButtonElement>('button')?.focus()
}
function chosenImage(event: Event) {
  const input = event.target as HTMLInputElement
  if (input.files?.length) void cover.choose(Array.from(input.files))
  input.value = ''
}

async function uploadCover() {
  const id = persisted.value?.id
  if (!id || uploading.value) return
  uploading.value = true
  coverIssue.value = undefined
  try {
    await cover.save(id)
    if (!alive) return
    emit('saved', id)
  } catch {
    if (alive) coverIssue.value = 'uploadError'
  } finally {
    uploading.value = false
  }
}

function saved(state: RecordingAdminState) {
  if (!cover.changed.value) {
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

onMounted(async () => {
  heading.value?.focus({ preventScroll: true })
  await Promise.all([load(), cover.load()])
  if (!props.target.focusCover || !alive) return
  await nextTick()
  coverSection.value?.scrollIntoView({ block: 'nearest' })
  coverSection.value?.querySelector<HTMLButtonElement>('button')?.focus({ preventScroll: true })
})
</script>

<template>
  <article :class="$style.page" aria-labelledby="workspace-heading">
    <header :class="$style.heading">
      <UiButton type="button" variant="ghost" :disabled="busy || uploading" @click="closeEditor">
        <ArrowLeft :size="18" aria-hidden="true" /> {{ t('back') }}
      </UiButton>
      <div :class="$style.hero">
        <span :class="$style.mark"><Music2 :size="27" aria-hidden="true" /></span>
        <div>
          <p v-if="form.placements[0]" :class="$style.help">
            {{ form.placements[0].title }}
          </p>
          <h1 id="workspace-heading" ref="heading" tabindex="-1">
            {{ caption }}
          </h1>
          <p :class="$style.help">
            {{ t('recordingEditor.description') }}
          </p>
        </div>
      </div>
    </header>
    <CatalogArtistEditor
      v-if="addingArtist" @close="addingArtist = false"
      @saved="state => { addCredit(state.id, state.entity.display_name || state.entity.name); addingArtist = false }"
      @open-artist="candidate => { addCredit(candidate.id, candidate.display_name || candidate.name); addingArtist = false }"
    />
    <div v-if="loading" aria-busy="true" :class="$style.editor">
      <UiSkeleton /><UiSkeleton />
    </div>
    <section v-else-if="persisted" :class="$style.editor" :aria-busy="uploading">
      <p :class="$style.help">
        {{ t('recordingEditor.saved') }}
      </p>
      <p v-if="uploading" role="status" :class="$style.help">
        {{ t(removing && !staged ? 'recordingEditor.coverRemoving' : 'recordingEditor.coverUploading') }}
      </p>
      <p v-if="coverIssue" role="alert" :class="$style.error">
        {{ t(removing && !staged ? 'recordingEditor.savedCoverResetFailed' : 'recordingEditor.savedCoverFailed') }}
      </p>
      <footer v-if="!uploading" :class="$style.actions">
        <UiButton variant="ghost" @click="closeEditor">
          {{ t('recordingEditor.finishWithoutCover') }}
        </UiButton>
        <UiButton variant="primary" @click="uploadCover">
          {{ t(removing && !staged ? 'recordingEditor.retryCoverReset' : 'recordingEditor.retryCover') }}
        </UiButton>
      </footer>
    </section>
    <form v-else :class="$style.editor" @submit.prevent="review ? confirm() : preview()">
      <section v-if="review" :class="$style.editor" :aria-label="t('recordingEditor.review')">
        <h2>{{ t('recordingEditor.review') }}</h2>
        <p :class="$style.help">
          {{ t('recordingEditor.reviewHelp', { title: review.body.recording.title }) }}
        </p>
        <p v-if="cover.changed.value" :class="$style.help">
          {{ t(staged ? 'recordingEditor.coverWillUpload' : 'recordingEditor.coverWillReset') }}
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
        <div :class="$style.overview">
          <section :class="$style.panel" aria-labelledby="recording-details-heading">
            <h2 id="recording-details-heading">
              {{ t('recordingEditor.details') }}
            </h2>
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
            <UiField id="recording-editor-aliases" v-model="form.aliases" :label="t('albumEditor.aliases')" :max-length="15050" :rows="2" :disabled="disabled" />
          </section>
          <section ref="coverSection" :class="$style.panel" aria-labelledby="recording-cover-heading">
            <h2 id="recording-cover-heading">
              {{ t('recordingEditor.cover') }}
            </h2>
            <UiSkeleton v-if="coverLoading" />
            <div v-else-if="image || savedCover" :class="$style.cover">
              <img v-if="image" :src="image" :alt="t('recordingEditor.coverPreview')">
              <div v-else :class="$style.fallback" role="status">
                <Image :size="32" aria-hidden="true" /> {{ t('recordingEditor.artworkUnavailable') }}
              </div>
              <UiIconButton :class="$style.remove" :label="t('recordingEditor.removeStagedCover')" :disabled="disabled" @click="clearCover">
                <X :size="20" aria-hidden="true" />
              </UiIconButton>
            </div>
            <UiFileUpload
              v-else :title="t('catalogArtworkAdmin.upload')" :hint="t('recordingEditor.coverHint')" formats="PNG · JPEG · WebP"
              :disabled="disabled || reading" @pick="coverInput?.click()" @files="cover.choose"
            />
            <input ref="coverInput" hidden type="file" accept="image/png,image/jpeg,image/webp" @change="chosenImage">
            <p v-if="staged" :class="$style.help">
              {{ staged.file.name }}
            </p>
            <p v-else-if="removing" role="status" :class="$style.help">
              {{ t('recordingEditor.coverWillReset') }}
            </p>
            <p v-else-if="artworkLoadFailed" role="status" :class="$style.help">
              {{ t('recordingEditor.artworkUnavailable') }}
            </p>
            <p v-if="coverIssue" role="alert" :class="$style.error">
              {{ t(`catalogArtworkAdmin.${coverIssue}`) }}
            </p>
          </section>
        </div>
        <section :class="$style.panel" aria-labelledby="recording-artists-heading">
          <h2 id="recording-artists-heading">
            {{ t('albumEditor.artists', { count: form.credits.length }) }}
          </h2>
          <ul v-if="form.credits.length" :class="$style.credits">
            <li v-for="(credit, i) in form.credits" :key="credit.artist_id" :class="$style.credit">
              <RecordingCreditCard :id="credit.artist_id" :name="creditNames[credit.artist_id] || credit.artist_id" />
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
            </li>
          </ul>
          <AlbumCatalogPicker kind="artist" :disabled="disabled || form.credits.length >= 50" @select="addCredit" />
          <UiButton type="button" variant="ghost" :disabled="disabled || form.credits.length >= 50" @click="addingArtist = true">
            {{ t('artistEditor.create') }}
          </UiButton>
        </section>
        <UiDisclosure :label="t('recordingEditor.editions')">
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
        <UiButton type="button" variant="ghost" :disabled="busy" @click="closeEditor">
          {{ t('artistEditor.cancel') }}
        </UiButton>
        <UiButton v-if="issue === 'conflict' || issue === 'loadFailed'" type="button" :disabled="busy" @click="load">
          {{ t('artistEditor.reload') }}
        </UiButton>
        <UiButton v-if="review" type="button" variant="ghost" :disabled="busy" @click="review = undefined">
          {{ t('recordingEditor.backToEdit') }}
        </UiButton>
        <UiButton v-if="ready && issue !== 'conflict' && issue !== 'forbidden'" type="submit" variant="primary" :disabled="busy || reading || !form.title.trim()" :aria-busy="busy">
          {{ t(review ? 'artistEditor.save' : 'recordingEditor.preview') }}
        </UiButton>
      </footer>
    </form>
  </article>
</template>

<style module lang="scss" src="./CatalogRecordingEditor.module.scss" />
