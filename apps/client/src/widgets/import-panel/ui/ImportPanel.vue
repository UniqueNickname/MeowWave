<script setup lang="ts">
import type { ImportErrorCode } from '../../../features/import-collection'
import type { AppLocale, Messages } from '../../../shared/i18n'
import { FileText, Music, Upload } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { fileImportItems, useImportCollection } from '../../../features/import-collection'
import { UiButton, UiPanel } from '../../../shared/ui'
import ImportConfirmation from './ImportConfirmation.vue'
import ImportFormatGuide from './ImportFormatGuide.vue'
import YandexImportPanel from './YandexImportPanel.vue'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { preview, error, busy, pickFile, addText, removeRow, clear } = useImportCollection()
const pasted = ref('')
const source = ref<'file' | 'yandex'>('yandex')
const fileItems = computed(() => fileImportItems(preview.value?.rows ?? []))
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
    <header :class="$style.header">
      <h1>{{ t('importTitle') }}</h1>
      <p>{{ t('importPageSubtitle') }}</p>
    </header>
    <div :class="$style.actions" role="group" :aria-label="t('importSourceHeading')">
      <UiButton :variant="source === 'yandex' ? 'primary' : 'soft'" :aria-pressed="source === 'yandex'" @click="source = 'yandex'">
        <Music :size="18" aria-hidden="true" />
        {{ t('importYandexTitle') }}
      </UiButton>
      <UiButton :variant="source === 'file' ? 'primary' : 'soft'" :aria-pressed="source === 'file'" @click="source = 'file'">
        <FileText :size="18" aria-hidden="true" />
        {{ t('importFileSource') }}
      </UiButton>
    </div>
    <YandexImportPanel v-if="source === 'yandex'" />
    <template v-else>
      <UiPanel :class="$style.panel" aria-labelledby="import-file-heading">
        <div :class="$style.header">
          <h2 id="import-file-heading">{{ t('importFileHeading') }}</h2>
          <p>{{ t('importFileHint') }}</p>
        </div>
        <div :class="$style['file-picker']">
          <div :class="$style['file-mark']" aria-hidden="true">
            <Upload :size="30" />
          </div>
          <strong>{{ t('importPickFile') }}</strong>
          <p>{{ t('importFileExtensions') }}</p>
          <UiButton variant="primary" :disabled="busy" @click="pickFile()">
            {{ t(busy ? 'importWorking' : 'importPickFile') }}
          </UiButton>
        </div>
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
            <h2 id="import-file-preview-heading">{{ t('importFilePreview') }}</h2>
            <p>{{ playlistTitle }} · {{ preview.format.toUpperCase() }} · {{ preview.encoding.toUpperCase() }}</p>
          </div>
          <UiButton variant="ghost" :disabled="busy" @click="clear">{{ t('importClear') }}</UiButton>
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
        <ImportConfirmation :source="preview.format" :items="fileItems" :initial-title="playlistTitle" />
      </UiPanel>
      <ImportFormatGuide />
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

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.paste {
  display: grid;
  gap: var(--space-xs);
  justify-items: start;
}

.file-picker {
  display: grid;
  justify-items: center;
  gap: var(--space-sm);
  padding: var(--space-lg);
  border: var(--border-width) dashed var(--color-border);
  border-radius: var(--radius-panel);
  background: var(--color-field);

  @include type.text-align-center;
}

.file-picker p {
  margin: 0;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.file-mark {
  display: grid;
  place-items: center;
  inline-size: 4rem;
  aspect-ratio: 1;
  border-radius: var(--radius-panel);
  background: var(--fill-accent);
  color: var(--color-on-accent);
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
</style>
