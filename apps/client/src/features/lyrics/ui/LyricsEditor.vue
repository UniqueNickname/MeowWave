<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LyricsEdit } from '../model/edit'
import type { LyricsText } from '../model/types'
import { computed, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField, UiModal } from '../../../shared/ui'

const props = defineProps<{ edit: LyricsEdit; text: LyricsText; mode: 'edit' | 'restore' }>()
const emit = defineEmits<{ close: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { status, error, saving } = props.edit
const fieldId = `lyrics-editor-${useId()}`
const headingId = `${fieldId}-heading`
const draft = ref(original())
const draftRevision = ref(status.value?.revision ?? 0)
const submitting = ref<string | null>(null)
const lineBreak = /\r?\n/u
const lines = computed(() => draft.value.split(lineBreak))
const sameCount = computed(() => lines.value.length === props.text.lines.length)
const changed = computed(() => sameCount.value && lines.value.some((line, index) => line !== props.text.lines[index]?.text))
const outdated = computed(() => draftRevision.value !== status.value?.revision)

function original() {
  return props.text.lines.map(line => line.text).join('\n')
}

function reloadDraft() {
  if (!status.value?.eligible || saving.value) return
  draftRevision.value = status.value.revision
  draft.value = original()
}

function save() {
  if (!changed.value || outdated.value || saving.value) return
  submitting.value = draft.value
  props.edit.act({ action: 'save', revision: draftRevision.value, lines: lines.value })
}

function restoreOriginal() {
  if (!status.value?.locked || saving.value) return
  draftRevision.value = status.value.revision
  submitting.value = ''
  props.edit.act({ action: 'rollback' })
}

watch(saving, (busy) => {
  if (busy || submitting.value === null) return
  const committed = !error.value && status.value?.revision !== draftRevision.value
    && (props.mode === 'restore'
      ? status.value?.locked === false && status.value.offset_ms === 0
      : status.value?.lines?.join('\n') === submitting.value)
  submitting.value = null
  if (committed) emit('close')
})
</script>

<template>
  <UiModal :aria-labelledby="headingId" :dismissible="!saving" @close="emit('close')">
    <div :class="$style.body">
      <h2 :id="headingId">
        {{ t(mode === 'edit' ? 'lyricsEditOpen' : 'lyricsEditRollback') }}
      </h2>
      <p v-if="error" role="alert">
        {{ t(error === 'conflict' ? 'lyricsEditConflict' : 'lyricsEditUnavailable') }}
      </p>
      <form v-if="mode === 'edit'" :class="$style.body" @submit.prevent="save">
        <UiField :id="fieldId" v-model="draft" :label="t('lyricsEditField')" :rows="7" :disabled="saving" />
        <p v-if="!sameCount" role="status">
          {{ t('lyricsEditSameCount', { count: text.lines.length }) }}
        </p>
        <p v-if="outdated" role="status">
          {{ t('lyricsEditReload') }}
        </p>
        <div :class="$style.actions">
          <UiButton v-if="outdated" variant="ghost" :disabled="saving" @click="reloadDraft">
            {{ t('lyricsEditLoadRevision') }}
          </UiButton>
          <UiButton v-else type="submit" variant="primary" :disabled="!changed || saving">
            {{ t('lyricsEditSave') }}
          </UiButton>
          <UiButton variant="ghost" :disabled="saving" @click="emit('close')">
            {{ t('lyricsEditClose') }}
          </UiButton>
        </div>
      </form>
      <template v-else>
        <p>{{ t('lyricsEditRollbackWarning') }}</p>
        <div :class="$style.actions">
          <UiButton variant="ghost" :disabled="saving" @click="emit('close')">
            {{ t('lyricsEditClose') }}
          </UiButton>
          <UiButton variant="primary" :disabled="saving" @click="restoreOriginal">
            {{ t('lyricsEditRollbackConfirm') }}
          </UiButton>
        </div>
      </template>
    </div>
  </UiModal>
</template>

<style module lang="scss">
.body {
  display: grid;
  gap: var(--space-sm);
}

.body h2, .body p {
  margin: 0;
}

.actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-xs);
}
</style>
