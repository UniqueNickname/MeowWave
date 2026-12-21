<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LyricsEdit } from '../model/edit'
import type { LyricsText } from '../model/types'
import { computed, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField } from '../../../shared/ui'

const props = defineProps<{ edit: LyricsEdit; text: LyricsText }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { status, error, saving } = props.edit
const fieldId = `lyrics-editor-${useId()}`
const draft = ref<string | null>(null)
const draftRevision = ref(0)
const submitting = ref<string | null>(null)
const body = computed({
  get: () => draft.value ?? '',
  set: (value: string) => { draft.value = value },
})
const lineBreak = /\r?\n/u
const lines = computed(() => body.value.split(lineBreak))
const sameCount = computed(() => lines.value.length === props.text.lines.length)
const changed = computed(() => sameCount.value && lines.value.some((line, index) => line !== props.text.lines[index]?.text))
const outdated = computed(() => draft.value !== null && draftRevision.value !== status.value?.revision)
const restore = ref(false)

function closeDraft(event: Event) {
  if (!(event.target as HTMLDetailsElement).open) {
    draft.value = null
    restore.value = false
  }
}

function begin() {
  if (!status.value?.eligible || saving.value) return
  restore.value = false
  submitting.value = null
  draftRevision.value = status.value.revision
  draft.value = props.text.lines.map(line => line.text).join('\n')
}

function save() {
  if (!changed.value || outdated.value || saving.value) return
  submitting.value = body.value
  props.edit.act({ action: 'save', revision: draftRevision.value, lines: lines.value })
  // Keep the form on failures. A committed revision is shown rather than a
  // speculative local text change; the action will reload on a CAS conflict.
}
watch(saving, (busy) => {
  if (busy || submitting.value === null) return
  if (!error.value && status.value?.revision !== draftRevision.value && status.value?.lines?.join('\n') === submitting.value)
    draft.value = null
  submitting.value = null
})
</script>

<template>
  <details :class="$style.editor" @toggle="closeDraft">
    <summary>{{ t('lyricsEditTitle') }}</summary>
    <div :class="$style.body">
      <p v-if="status?.locked" role="status">
        {{ t('lyricsEditLocked', { revision: status.revision }) }}
      </p>
      <p v-else>
        {{ t('lyricsEditLocal') }}
      </p>
      <form v-if="draft !== null" :class="$style.form" @submit.prevent="save">
        <UiField :id="fieldId" v-model="body" :label="t('lyricsEditField')" :rows="3" :disabled="saving" />
        <p v-if="!sameCount" role="status">
          {{ t('lyricsEditSameCount', { count: text.lines.length }) }}
        </p>
        <p v-if="outdated" role="status">
          {{ t('lyricsEditReload') }}
        </p>
        <div :class="$style.actions">
          <UiButton v-if="outdated" variant="ghost" :disabled="saving" @click="begin">
            {{ t('lyricsEditLoadRevision') }}
          </UiButton>
          <UiButton v-else type="submit" variant="primary" :disabled="!changed || saving">
            {{ t('lyricsEditSave') }}
          </UiButton>
          <UiButton variant="ghost" :disabled="saving" @click="draft = null">
            {{ t('lyricsEditClose') }}
          </UiButton>
        </div>
      </form>
      <div v-else :class="$style.actions">
        <UiButton variant="ghost" :disabled="saving" @click="begin">
          {{ t('lyricsEditOpen') }}
        </UiButton>
        <UiButton v-if="status?.locked && !restore" variant="ghost" :disabled="saving" @click="restore = true">
          {{ t('lyricsEditRollback') }}
        </UiButton>
        <template v-if="restore">
          <p>{{ t('lyricsEditRollbackWarning') }}</p>
          <UiButton variant="ghost" :disabled="saving" @click="edit.act({ action: 'rollback' }); restore = false">
            {{ t('lyricsEditRollbackConfirm') }}
          </UiButton>
          <UiButton variant="ghost" @click="restore = false">
            {{ t('lyricsEditClose') }}
          </UiButton>
        </template>
      </div>
    </div>
  </details>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.editor {
  flex: none;

  @include type.text-style(secondary);
}

.editor summary {
  cursor: pointer;
}

.body {
  display: grid;
  gap: var(--space-xs);
  max-block-size: min(34dvh, 17rem);
  overflow-y: auto;
  padding: var(--space-xs);
}

.body p {
  margin: 0;
}

.form {
  display: grid;
  gap: var(--space-xs);
}

.actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-xs);
}
</style>
