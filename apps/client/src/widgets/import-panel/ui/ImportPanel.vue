<script setup lang="ts">
import type { ImportErrorCode } from '../../../features/import-collection'
import type { AppLocale, Messages } from '../../../shared/i18n'
import { FileText, Music } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { fileImportItems, useImportCollection } from '../../../features/import-collection'
import { UiButton, UiPanel } from '../../../shared/ui'
import ImportConfirmation from './ImportConfirmation.vue'
import YandexImportPanel from './YandexImportPanel.vue'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { preview, error, busy, pickFile, addText, removeRow, clear } = useImportCollection()
const pasted = ref('')
const source = ref<'file' | 'yandex'>('yandex')
const fileItems = computed(() => fileImportItems(preview.value?.rows ?? []))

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
    <UiPanel v-else :class="$style.panel">
      <h2>{{ t('importFileSource') }}</h2>
      <p>{{ t('importDescription') }}</p>
      <div :class="$style.actions">
        <UiButton :disabled="busy" @click="pickFile()">
          {{ t('importPickFile') }}
        </UiButton>
        <UiButton v-if="preview" variant="ghost" :disabled="busy" @click="clear">
          {{ t('importClear') }}
        </UiButton>
      </div>
      <form :class="$style.paste" @submit.prevent="submitPasted">
        <label for="import-paste" :class="$style['paste-label']">{{ t('importPasteLabel') }}</label>
        <textarea id="import-paste" v-model="pasted" rows="4" :placeholder="t('importPastePlaceholder')" />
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
      <template v-if="preview">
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
          <div>
            <dt>{{ t('importChecksumLabel') }}</dt>
            <dd>{{ preview.checksum }}</dd>
          </div>
        </dl>
        <table :class="$style.rows">
          <thead>
            <tr>
              <th>{{ t('importColumnTitle') }}</th>
              <th>{{ t('importColumnArtists') }}</th>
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
              <td>{{ formatDuration(row.durationMs) }}</td>
              <td>
                <UiButton variant="ghost" :aria-label="t('importRemoveRow')" :disabled="busy" @click="removeRow(row.id)">
                  {{ t('importRemoveRow') }}
                </UiButton>
              </td>
            </tr>
          </tbody>
        </table>
        <ImportConfirmation :source="preview.format" :items="fileItems" :initial-title="preview.fileName" />
      </template>
    </UiPanel>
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

.paste textarea {
  inline-size: min(100%, 36rem);
  padding: var(--space-xs);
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
