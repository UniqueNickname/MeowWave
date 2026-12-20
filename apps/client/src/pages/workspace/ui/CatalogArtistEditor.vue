<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ArtistCandidate, ArtistState } from '../../../shared/platform/catalog-artist-admin'
import { Archive, ImagePlus, UserRound } from '@lucide/vue'
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure, UiField, UiModal, UiSkeleton } from '../../../shared/ui'
import { useArtistEditor } from '../model/useArtistEditor'

const props = defineProps<{ artistId?: string; artwork?: boolean }>()
const emit = defineEmits<{ close: []; saved: [value: ArtistState]; artwork: []; openArtist: [candidate: ArtistCandidate] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const modal = ref<InstanceType<typeof UiModal>>()
const {
  form, original, loading, working, issue, plan, candidates, truncated, confirmed, archived, dirty, disabled,
  load, check, resetPreview, save, prepareArchive, archive,
} = useArtistEditor(value => emit('saved', value))

onMounted(() => { void load(props.artistId) })
function close() { modal.value?.dismiss() }
</script>

<template>
  <UiModal
    ref="modal" size="wide" :dismissible="!working"
    :aria-label="t(artistId ? 'artistEditor.edit' : 'artistEditor.create')" @close="$emit('close')"
  >
    <div :class="$style.editor">
      <header :class="$style.heading">
        <UserRound :size="21" aria-hidden="true" />
        <h2>{{ t(artistId ? 'artistEditor.edit' : 'artistEditor.create') }}</h2>
      </header>
      <div v-if="loading" aria-busy="true" :aria-label="t('artistEditor.loading')" :class="$style.fields">
        <UiSkeleton />
        <UiSkeleton />
      </div>
      <form v-else :class="$style.form" @submit.prevent="save">
        <p v-if="archived" role="status" :class="$style.help">
          {{ t('artistEditor.archived') }}
        </p>
        <template v-if="issue !== 'loadFailed'">
          <div :class="$style.fields">
            <UiField
              id="artist-editor-name" v-model="form.name" :label="t('artistEditor.name')" required
              :max-length="300" :disabled="disabled" autocomplete="off" @update:model-value="resetPreview"
            />
            <div v-if="!archived" :class="$style['name-tools']">
              <UiButton type="button" variant="ghost" :disabled="disabled || !form.name.trim()" @click="check">
                {{ t('artistEditor.checkName') }}
              </UiButton>
            </div>
            <UiField id="artist-editor-display" v-model="form.display" :label="t('artistEditor.display')" :disabled="disabled" :max-length="300" />
            <UiField id="artist-editor-aliases" v-model="form.aliases" :label="t('artistEditor.aliases')" :disabled="disabled" :rows="2" :max-length="15050" />
            <UiField id="artist-editor-biography" v-model="form.biography" :label="t('artistEditor.biography')" :disabled="disabled" :rows="3" :max-length="4000" />
            <div :class="$style.pair">
              <UiField id="artist-editor-language" v-model="form.language" :label="t('artistEditor.language')" :disabled="disabled" :max-length="24" placeholder="ru, en, ja" />
              <UiField id="artist-editor-country" v-model="form.country" :label="t('artistEditor.country')" :disabled="disabled" :max-length="2" placeholder="RU, US, JP" />
            </div>
          </div>
          <div v-if="!archived && (candidates.length || truncated)" :class="$style.notice" aria-live="polite">
            <strong>{{ t('artistEditor.candidates') }}</strong>
            <p :class="$style.help">
              {{ t('artistEditor.candidatesHelp') }}
            </p>
            <ul :class="$style.ids">
              <li v-for="candidate in candidates" :key="candidate.id">
                <UiButton type="button" variant="ghost" :disabled="working" @click="$emit('openArtist', candidate)">
                  {{ candidate.display_name || candidate.name }}
                </UiButton>
                <small :class="$style.help">{{ [candidate.country, ...candidate.external_ids.map(id => `${id.provider}: ${id.external_id}`), candidate.id].filter(Boolean).join(' · ') }}</small>
              </li>
            </ul>
            <label v-if="form.name.trim() !== original?.entity.name" :class="$style.confirm">
              <input v-model="confirmed" type="checkbox" :disabled="disabled">
              {{ t('artistEditor.separateArtist') }}
            </label>
          </div>
        </template>
        <UiDisclosure v-if="original && !plan" compact :label="t('artistEditor.additional')">
          <div :class="$style.fields">
            <div v-if="original.external_ids.length">
              <strong>{{ t('artistEditor.identifiers') }}</strong>
              <ul :class="$style.ids">
                <li v-for="id in original.external_ids" :key="`${id.provider}:${id.external_id}`">
                  {{ id.provider }}: <code>{{ id.external_id }}</code>
                </li>
              </ul>
            </div>
            <p v-if="dirty && !archived" :class="$style.help">
              {{ t('artistEditor.saveFirst') }}
            </p>
            <div v-if="!archived" :class="$style.extras">
              <UiButton v-if="artwork" type="button" variant="ghost" :disabled="dirty || working" @click="$emit('artwork')">
                <ImagePlus :size="16" aria-hidden="true" /> {{ t('catalogArtworkAdmin.edit') }}
              </UiButton>
              <UiButton type="button" variant="ghost" :disabled="dirty || working || issue === 'conflict'" @click="prepareArchive">
                <Archive :size="16" aria-hidden="true" /> {{ t('artistEditor.archive') }}
              </UiButton>
            </div>
          </div>
        </UiDisclosure>
        <p v-if="issue" role="alert" :class="$style.error">
          {{ t(`artistEditor.${issue}`) }}
        </p>
        <div v-if="plan" :class="$style.notice">
          <strong>{{ t('artistEditor.archiveTitle') }}</strong>
          <p :class="$style.help">
            {{ t('artistEditor.archiveHelp') }}
          </p>
        </div>
        <footer :class="$style.actions">
          <template v-if="plan">
            <UiButton type="button" variant="ghost" :disabled="working" @click="plan = undefined">
              {{ t('artistEditor.cancel') }}
            </UiButton>
            <UiButton type="button" variant="primary" :disabled="working" @click="archive">
              {{ t('artistEditor.archive') }}
            </UiButton>
          </template>
          <template v-else>
            <UiButton type="button" variant="ghost" :disabled="working" @click="close">
              {{ t('artistEditor.cancel') }}
            </UiButton>
            <UiButton v-if="issue === 'loadFailed' || issue === 'conflict'" type="button" variant="ghost" :disabled="working" @click="load(artistId)">
              {{ t('artistEditor.reload') }}
            </UiButton>
            <UiButton v-if="!archived && issue !== 'loadFailed'" type="submit" variant="primary" :disabled="disabled || issue === 'conflict' || !form.name.trim()">
              {{ t('artistEditor.save') }}
            </UiButton>
          </template>
        </footer>
      </form>
    </div>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.editor, .form, .fields {
  display: grid;
  gap: var(--space-md);
}

.heading, .actions, .confirm {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
}

.heading h2 {
  margin: 0;
}

.actions, .extras {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.actions {
  justify-content: flex-end;
}

.name-tools {
  margin-block-start: calc(-1 * var(--space-sm));
}

.pair {
  display: grid;
  gap: var(--space-sm);
  grid-template-columns: repeat(2, minmax(0, 1fr));
}

.notice {
  display: grid;
  gap: var(--space-xs);
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
  overflow-wrap: anywhere;
}

.help, .error {
  margin: 0;

  @include type.text-style(secondary);
}

.help {
  color: var(--color-text-secondary);
}

.error {
  color: var(--color-error);
}

.ids {
  display: grid;
  gap: var(--space-xs);
  padding-inline-start: var(--space-md);
  margin: 0;
  overflow-wrap: anywhere;
}

.ids small {
  display: block;
}
</style>
