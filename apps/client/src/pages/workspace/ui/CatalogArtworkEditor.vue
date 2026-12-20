<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ArtworkAdminState, ArtworkEdit, ArtworkOption, CatalogArtworkTarget } from '../../../shared/platform'
import { computed, onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { artworkFileLimit, changeArtwork, invalidateArtworkChoice, previewArtworkOption, previewAutomaticArtistArtwork, readArtworkOptions, readArtworkUpload, uploadArtwork } from '../../../shared/platform'
import { UiAlbumCard, UiButton, UiFileUpload, UiModal, UiSkeleton, UiSwitch } from '../../../shared/ui'

const props = defineProps<{ target: CatalogArtworkTarget }>()
const emit = defineEmits<{ updated: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const open = ref(false)
const busy = ref(false)
const loading = ref(false)
const unavailable = ref(false)
const issue = ref<'loadError' | 'saveError' | 'invalidFile' | 'conflict' | 'uploadError'>()
const current = ref<ArtworkAdminState>()
const automaticPreview = ref<string | null>(null)
const previews = ref<Partial<Record<ArtworkOption, string | null>>>({})
const availablePreviews = computed(() => current.value?.options.filter(option => previews.value[option.choice]) ?? [])
const missingPreview = computed(() => current.value?.options.some(option => previews.value[option.choice] === null) ?? false)
const picker = ref<HTMLInputElement>()
let generation = 0
onScopeDispose(() => { generation++ })

function errorCode(error: unknown) {
  if (typeof error === 'string') return error
  if (typeof error === 'object' && error && 'code' in error) return error.code
  return undefined
}

async function load() {
  const stamp = ++generation
  loading.value = true
  issue.value = undefined
  previews.value = {}
  automaticPreview.value = null
  try {
    const options = await readArtworkOptions(props.target)
    if (stamp !== generation) return
    current.value = options
    unavailable.value = false
    const automatic = previewAutomaticArtistArtwork(props.target).then((artwork) => {
      if (stamp === generation) automaticPreview.value = artwork
    })
    for (const option of options.options) {
      if (stamp !== generation) return
      const artwork = await previewArtworkOption(props.target, option)
      if (stamp !== generation) return
      previews.value = { ...previews.value, [option.choice]: artwork }
    }
    await automatic
  }
  catch {
    if (stamp === generation) {
      current.value = undefined
      unavailable.value = true
      issue.value = 'loadError'
    }
  }
  finally {
    if (stamp === generation) loading.value = false
  }
}

function show() {
  open.value = true
  void load()
}

defineExpose({ show })

function close() {
  generation++
  open.value = false
  loading.value = false
  busy.value = false
}

async function run(change: (revision: number, request: string) => Promise<ArtworkAdminState>, fallback: 'saveError' | 'uploadError') {
  if (busy.value || !current.value) return
  const stamp = generation
  busy.value = true
  issue.value = undefined
  try {
    const result = await change(current.value.revision, crypto.randomUUID())
    if (stamp !== generation) return
    current.value = result
    invalidateArtworkChoice(props.target)
    emit('updated')
  }
  catch (error) {
    if (stamp !== generation) return
    const code = errorCode(error)
    if (code === 'SYNC_CONFLICT') issue.value = 'conflict'
    else if (code === 'VALIDATION_FAILED' && fallback === 'uploadError') issue.value = 'invalidFile'
    else issue.value = fallback
  }
  finally {
    if (stamp === generation) busy.value = false
  }
}

function edit(value: ArtworkEdit) {
  void run((revision, request) => changeArtwork(props.target, revision, value, request), 'saveError')
}

function take(files: File[]) {
  if (busy.value) return
  const file = files[0]
  if (files.length !== 1 || !file || file.size < 1 || file.size > artworkFileLimit) {
    issue.value = 'invalidFile'
    return
  }
  void run(async (revision, request) => uploadArtwork(props.target, revision, await readArtworkUpload(file), request), 'uploadError')
}

function chooseFile(event: Event) {
  const element = event.target as HTMLInputElement
  if (element.files?.length) take(Array.from(element.files))
  element.value = ''
}
</script>

<template>
  <UiModal v-if="open" size="wide" aria-labelledby="catalog-artwork-admin-title" :dismissible="!busy" @close="close">
    <section :class="$style.editor" :aria-busy="busy || loading">
      <h2 id="catalog-artwork-admin-title">
        {{ t('catalogArtworkAdmin.title') }}
      </h2>
      <p v-if="issue" role="alert" :class="$style.feedback">
        {{ t(`catalogArtworkAdmin.${issue}`) }}
      </p>
      <UiButton v-if="unavailable || issue === 'conflict'" type="button" variant="ghost" :disabled="loading" @click="load">
        {{ t('authRetry') }}
      </UiButton>
      <template v-if="current">
        <p v-if="current.selected" role="status">
          {{ t('catalogArtworkAdmin.selected', { source: t(`catalogArtworkAdmin.sources.${current.selected}`) }) }}
        </p>
        <div v-if="automaticPreview || availablePreviews.length" :class="$style.options">
          <UiAlbumCard
            v-if="automaticPreview"
            :title="t('catalogArtworkAdmin.automatic')"
            :subtitle="t('catalogArtworkAdmin.preview')"
            :artwork="automaticPreview" :pressed="!current.selected"
            :disabled="busy || issue === 'conflict'"
            @open="current.selected || current.locked ? edit({ operation: 'reset' }) : undefined"
          />
          <UiAlbumCard
            v-for="option in availablePreviews" :key="option.choice"
            :title="t(`catalogArtworkAdmin.sources.${option.choice}`)"
            :subtitle="t('catalogArtworkAdmin.preview')"
            :artwork="previews[option.choice] ?? null" :pressed="current.selected === option.choice"
            :disabled="busy || issue === 'conflict'"
            @open="edit({ operation: 'select', choice: option.choice })"
          />
        </div>
        <div v-else-if="loading" :class="$style.options">
          <UiSkeleton shape="square" />
        </div>
        <div v-if="missingPreview && !loading" :class="$style.controls">
          <p role="status">
            {{ t('catalogArtworkAdmin.previewUnavailable') }}
          </p>
          <UiButton variant="ghost" :disabled="busy" @click="load">
            {{ t('authRetry') }}
          </UiButton>
        </div>
        <input ref="picker" type="file" accept="image/png,image/jpeg,image/webp" hidden :disabled="busy || issue === 'conflict'" @change="chooseFile">
        <UiFileUpload
          :title="t('catalogArtworkAdmin.upload')" :hint="t('catalogArtworkAdmin.uploadHint')"
          formats="PNG · JPEG · WebP" :disabled="busy || issue === 'conflict'"
          @pick="picker?.click()" @files="take"
        />
        <div :class="$style.controls">
          <UiSwitch
            id="catalog-artwork-lock" :model-value="current.locked" :label="t('catalogArtworkAdmin.lock')"
            :disabled="busy || issue === 'conflict' || !current.selected"
            @update:model-value="edit({ operation: 'set_lock', locked: $event })"
          />
          <label for="catalog-artwork-lock">{{ t('catalogArtworkAdmin.lock') }}</label>
        </div>
      </template>
      <UiSkeleton v-else-if="loading" shape="square" />
      <div :class="$style.actions">
        <UiButton v-if="current && !automaticPreview" variant="ghost" :disabled="busy || issue === 'conflict' || (!current.selected && !current.locked)" @click="edit({ operation: 'reset' })">
          {{ t('catalogArtworkAdmin.reset') }}
        </UiButton>
        <UiButton :disabled="busy" @click="close">
          {{ t('catalogArtworkAdmin.done') }}
        </UiButton>
      </div>
    </section>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.editor {
  display: grid;
  gap: var(--space-md);
}

.editor h2 {
  @include type.text-style(section);
}

.editor :is(h2, p) {
  margin: 0;
}

.options {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 8rem), 1fr));
  gap: var(--space-sm);
}

.controls, .actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}

.actions {
  justify-content: flex-end;
}

.feedback {
  color: var(--color-error);
}
</style>
