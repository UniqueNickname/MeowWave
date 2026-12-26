<script setup lang="ts">
import type { ImportErrorCode } from '../../../features/import-collection'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LocalAudioDraft } from '../../../shared/platform'
import { computed, nextTick, onMounted, ref, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute } from 'vue-router'
import { fileImportItems, useImportCollection } from '../../../features/import-collection'
import { getNativeRuntime } from '../../../shared/platform'
import { UiButton, UiFileUpload, UiPanel } from '../../../shared/ui'
import { useImportJobs } from '../model/importJobs'
import { useLocalAudioImport } from '../model/localAudioImportSession'
import ImportConfirmation from './ImportConfirmation.vue'
import ImportFormatGuide from './ImportFormatGuide.vue'
import ImportJobsPanel from './ImportJobsPanel.vue'
import ImportSourceButtons from './ImportSourceButtons.vue'
import LocalAudioScanPanel from './LocalAudioScanPanel.vue'
import YandexImportPanel from './YandexImportPanel.vue'

defineProps<{ canProposeLocalAudio?: boolean }>()

defineEmits<{ localAudioDraft: [value: LocalAudioDraft] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { preview, error, busy, pickFile, dropFiles, addText, removeRow, clear } = useImportCollection()
const manager = useImportJobs()
const { openJob, openId, jobs } = manager
const pasted = ref('')
const { source } = useLocalAudioImport()
const localSupported = ref(false)
const sourceTarget = shallowRef<HTMLElement>()
const historyTarget = shallowRef<HTMLElement>()
const desktopHeader = computed(() => !!sourceTarget.value)
const historyVisible = ref(false)
// Expose persisted jobs when returning to the importer, while keeping the
// empty history out of the way. A manual collapse stays in effect.
let historyInitialized = false
watch(() => jobs.value.length, count => {
  if (!historyInitialized && count) {
    historyInitialized = true
    if (!openJob.value) historyVisible.value = true
  }
}, { immediate: true })
const route = useRoute()
async function updateHeader() {
  await nextTick()
  sourceTarget.value = document.getElementById('import-source-tabs') ?? undefined
  historyTarget.value = document.getElementById('import-history-action') ?? undefined
}
onMounted(updateHeader)
watch(() => route?.name, updateHeader, { flush: 'post' })
onMounted(() => { void getNativeRuntime().then(runtime => { localSupported.value = runtime?.platform === 'windows' }, () => {}) })
const fileItems = computed(() => fileImportItems(preview.value?.rows ?? []))
const sourceAlbums = computed(() => Object.fromEntries((preview.value?.rows ?? []).filter(row => !row.pathOutsideRoot).flatMap((row, index) => {
  const item = fileItems.value[index]
  return item && row.release ? [[item.line_id, row.release]] : []
})))
const playlistTitle = computed(() => {
  const name = preview.value?.fileName ?? ''
  if (!name || name === 'pasted')
    return t('importPastedPlaylistTitle')
  const extension = name.lastIndexOf('.')
  return extension > 0 ? name.slice(0, extension) : name
})

const errorKeys: Record<ImportErrorCode, keyof Messages> = {
  IMPORT_FILE_TOO_LARGE: 'importErrorTooLarge',
  IMPORT_TOO_MANY_LINES: 'importErrorTooManyLines',
  IMPORT_ENCODING_UNKNOWN: 'importErrorEncoding',
  IMPORT_NOT_A_PLAYLIST: 'importErrorNotPlaylist',
  IMPORT_EMPTY: 'importErrorEmpty',
  IMPORT_MULTIPLE_FILES: 'importErrorMultipleFiles',
}

const errorKey = computed(() => error.value ? errorKeys[error.value] : null)
const duplicateIds = computed(() => new Set(preview.value?.duplicateIds ?? []))
const unavailableIds = computed(() => new Set(preview.value?.unavailableIds ?? []))

function formatDuration(ms?: number): string {
  if (ms === undefined)
    return ''
  const minutes = Math.floor(ms / 60_000)
  const seconds = Math.floor(ms / 1000) % 60
  return `${minutes}:${String(seconds).padStart(2, '0')}`
}

function submitPasted() {
  addText(pasted.value)
  if (!error.value)
    pasted.value = ''
}
</script>

<template>
  <section :class="$style.panel" :aria-label="t('importTitle')">
    <header v-if="!desktopHeader" :class="$style.header">
      <h1>{{ t('importTitle') }}</h1>
      <p>{{ t('importPageSubtitle') }}</p>
    </header>
    <Teleport v-if="historyTarget" :to="historyTarget">
      <UiButton variant="ghost" :aria-expanded="historyVisible" @click="historyVisible = !historyVisible">
        {{ t('importJobsHeading') }}
      </UiButton>
    </Teleport>
    <ImportJobsPanel v-if="source !== 'local'" v-show="!desktopHeader || historyVisible" />
    <template v-if="openJob && source !== 'local'">
      <UiButton variant="ghost" @click="clear(); openId = null">
        {{ t('importNewJob') }}
      </UiButton>
      <ImportConfirmation :key="openJob.id" :job="openJob" :source="openJob.source" :items="openJob.items" :initial-title="openJob.initialTitle" :source-albums="openJob.sourceAlbums" />
    </template>
    <template v-else>
      <Teleport v-if="sourceTarget" :to="sourceTarget">
        <ImportSourceButtons v-model="source" :local-supported="localSupported" />
      </Teleport>
      <ImportSourceButtons v-else v-model="source" :local-supported="localSupported" />
      <YandexImportPanel v-if="source === 'yandex'" />
      <LocalAudioScanPanel v-else-if="source === 'local'" :can-propose="canProposeLocalAudio" @draft="$emit('localAudioDraft', $event)" />
      <div v-else :class="$style['file-layout']">
        <UiPanel :class="$style.panel" aria-labelledby="import-file-heading">
          <div :class="$style.header">
            <h2 id="import-file-heading">
              {{ t('importFileHeading') }}
            </h2>
            <p>{{ t('importFileHint') }}</p>
          </div>
          <UiFileUpload
            :title="t('importPickFile')" :hint="t('importFileDropHint')" :formats="t('importFileExtensions')"
            :file-name="preview?.rows.some(row => row.origin === 'file') ? preview.fileName : undefined"
            :disabled="busy" @pick="pickFile()" @files="dropFiles"
          />
          <form :class="$style.paste" @submit.prevent="submitPasted">
            <label for="import-paste">{{ t('importPasteLabel') }}</label>
            <textarea id="import-paste" v-model="pasted" rows="5" :placeholder="t('importPastePlaceholder')" :disabled="busy" />
            <UiButton type="submit" :disabled="busy || !pasted.trim()">
              {{ t('importAddText') }}
            </UiButton>
          </form>
          <p v-if="errorKey" role="alert">
            {{ t(errorKey) }}
          </p>
          <p v-if="preview?.warnings.length" :class="$style.warning">
            {{ t('importSkippedRows') }}
          </p>
        </UiPanel>
        <UiPanel v-if="preview" :class="$style.panel" aria-labelledby="import-file-preview-heading">
          <div :class="$style['preview-heading']">
            <div :class="$style.header">
              <h2 id="import-file-preview-heading">
                {{ t('importFilePreview') }}
              </h2>
              <p>{{ playlistTitle }} · {{ preview.format.toUpperCase() }} · {{ preview.encoding.toUpperCase() }}</p>
            </div>
            <UiButton variant="ghost" :disabled="busy" @click="clear">
              {{ t('importClear') }}
            </UiButton>
          </div>
          <dl :class="$style.summary">
            <div>
              <dt>{{ t('importRowsLabel') }}</dt>
              <dd>{{ preview.rows.length }}</dd>
            </div>
            <div>
              <dt>{{ t('importDuplicatesLabel') }}</dt>
              <dd>{{ preview.duplicateIds.length }}</dd>
            </div>
            <div>
              <dt>{{ t('importUnavailableLabel') }}</dt>
              <dd>{{ preview.unavailableIds.length }}</dd>
            </div>
          </dl>
          <div :class="$style['table-scroll']">
            <table :class="$style.rows">
              <thead>
                <tr>
                  <th>{{ t('importColumnTitle') }}</th>
                  <th>{{ t('importColumnArtists') }}</th>
                  <th>{{ t('importColumnAlbum') }}</th>
                  <th>{{ t('importColumnDuration') }}</th>
                  <th>
                    <span class="visually-hidden">{{ t('importRemoveRow') }}</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="row in preview.rows" :key="row.id">
                  <td>
                    {{ row.title }}
                    <span v-if="duplicateIds.has(row.id)" :class="$style.tag">{{ t('importDuplicateTag') }}</span>
                    <span v-if="unavailableIds.has(row.id)" :class="$style.tag">{{ t('importOutsideRootTag') }}</span>
                  </td>
                  <td>{{ row.artists.join(', ') }}</td>
                  <td>{{ row.release || '—' }}</td>
                  <td>{{ formatDuration(row.durationMs) || '—' }}</td>
                  <td>
                    <UiButton variant="ghost" :aria-label="t('importRemoveRow')" :disabled="busy" @click="removeRow(row.id)">
                      {{ t('importRemoveRow') }}
                    </UiButton>
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
          <ImportConfirmation :source="preview.format" :items="fileItems" :initial-title="playlistTitle" :source-albums="sourceAlbums" />
        </UiPanel>
        <ImportFormatGuide :class="$style.guide" />
      </div>
    </template>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: flex;
  flex-direction: column;
  gap: var(--space-md);
}

.header {
  display: grid;
  gap: var(--space-xs);
}

.header h1, .header p {
  margin: 0;
}

.header p {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.paste {
  display: grid;
  gap: var(--space-xs);
  justify-items: start;
}

.preview-heading {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
}

.table-scroll {
  max-block-size: 28rem;
  overflow: auto;
}

.paste textarea {
  inline-size: 100%;
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);
}

.warning {
  color: var(--color-warning, var(--color-error));
}

.summary {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-md);
  margin: 0;

  > div {
    display: flex;
    flex-direction: column;
  }

  dt {
    @include type.text-style(compact);

    color: var(--color-text-secondary);
  }
}

.rows {
  inline-size: 100%;
  border-collapse: collapse;

  th,
  td {
    padding: var(--space-xs);

    @include type.text-align-start;

    border-block-end: 1px solid var(--color-panel-border);
  }
}

.tag {
  margin-inline-start: var(--space-xs);
  padding: 0 var(--space-xs);
  border-radius: var(--radius-control);

  @include type.text-style(compact);

  background: var(--color-selected);
}

.file-layout {
  display: grid;
  align-items: start;
  gap: var(--space-md);
  min-inline-size: 0;
}

:global(:root[data-ambient-desktop]) .file-layout {
  grid-template-columns: minmax(0, 0.9fr) minmax(0, 1.1fr);
}

:global(:root[data-ambient-desktop]) .file-layout > * {
  min-inline-size: 0;
}

:global(:root[data-ambient-desktop]) .guide {
  grid-column: 1;
}

:global(:root[data-ambient-desktop]) .file-layout > [aria-labelledby="import-file-preview-heading"] {
  grid-column: 2;
  grid-row: 1 / span 2;
}

@container (max-width: 850px) {
  :global(:root[data-ambient-desktop]) .file-layout {
    grid-template-columns: minmax(0, 1fr);
  }

  :global(:root[data-ambient-desktop]) .file-layout > [aria-labelledby="import-file-preview-heading"] {
    grid-column: 1;
    grid-row: auto;
  }
}
</style>
