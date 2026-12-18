<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecommendationSettings, RecommendationSettingsChange } from '../../../shared/platform'
import type { Draft } from '../model/form'
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { readRecommendationSettings, requiresProfileRefresh, saveRecommendationSettings } from '../../../shared/platform'
import { UiButton, UiDisclosure, UiField, UiModal, UiPanel, UiSwitch } from '../../../shared/ui'
import { changeFromDraft, generationKeys, limits, toDraft } from '../model/form'
import RecommendationScheduleCard from './RecommendationScheduleCard.vue'

const emit = defineEmits<{ expired: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const source = ref<RecommendationSettings>()
const draft = ref<Draft>()
const busy = ref(false)
const confirmReset = ref(false)
const saved = ref(false)
const error = ref<'offline' | 'conflict' | 'denied' | 'invalid' | 'error' | 'refreshFailed'>()
const proposed = computed(() => source.value && draft.value && changeFromDraft(draft.value, source.value.version))
const dirty = computed(() => source.value && draft.value && JSON.stringify(draft.value) !== JSON.stringify(toDraft(source.value)))
let alive = true
let pending: { fingerprint: string; id: string } | undefined
onBeforeUnmount(() => { alive = false })
onMounted(load)

function handle(reason: unknown, writing: boolean) {
  const code = String(reason)
  if (requiresProfileRefresh(reason) || code.includes('AUTH_FORBIDDEN')) {
    source.value = undefined
    draft.value = undefined
    error.value = 'denied'
    emit('expired')
  } else if (code.includes('SYNC_CONFLICT')) {
    error.value = 'conflict'
  } else if (writing && code.includes('VALIDATION')) {
    error.value = 'invalid'
  } else {
    error.value = code.includes('SERVER_UNREACHABLE') ? 'offline' : 'error'
  }
}

async function load() {
  busy.value = true
  error.value = undefined
  saved.value = false
  try {
    const response = await readRecommendationSettings()
    if (!alive) return
    source.value = response
    draft.value = toDraft(response)
    pending = undefined
  } catch (reason) {
    if (alive) handle(reason, false)
  } finally {
    if (alive) busy.value = false
  }
}

async function submit(change: RecommendationSettingsChange | undefined) {
  if (!change || busy.value) return
  confirmReset.value = false
  busy.value = true
  saved.value = false
  error.value = undefined
  const fingerprint = JSON.stringify(change)
  if (pending?.fingerprint !== fingerprint) pending = { fingerprint, id: crypto.randomUUID() }
  try {
    await saveRecommendationSettings(change, pending.id)
  } catch (reason) {
    if (alive) {
      handle(reason, true)
      busy.value = false
    }
    return
  }
  if (!alive) return
  pending = undefined
  try {
    const response = await readRecommendationSettings()
    if (!alive) return
    source.value = response
    draft.value = toDraft(response)
    saved.value = true
  } catch {
    if (!alive) return
    source.value = undefined
    draft.value = undefined
    error.value = 'refreshFailed'
  } finally {
    if (alive) busy.value = false
  }
}
</script>

<template>
  <section :class="$style.page" :aria-label="t('recAdmin.title')" :aria-busy="busy">
    <p :class="$style.lead">
      {{ t('recAdmin.description') }}
    </p>
    <p v-if="error" role="alert" :class="$style.error">
      {{ t(`recAdmin.${error}`) }}
    </p>
    <template v-if="source && draft">
      <form :class="$style.form" @submit.prevent="submit(proposed || undefined)">
        <div :class="[$style.actions, $style['save-bar']]">
          <UiButton type="submit" variant="primary" :disabled="busy || !dirty || !proposed || error === 'conflict'">
            {{ busy ? t('recAdmin.saving') : t('recAdmin.save') }}
          </UiButton>
          <UiButton :disabled="busy || error === 'conflict'" @click="confirmReset = true">
            {{ t('recAdmin.reset') }}
          </UiButton>
          <UiButton v-if="error === 'conflict'" @click="load">
            {{ t('recAdmin.reload') }}
          </UiButton>
          <span v-if="saved && !dirty" role="status">{{ t('recAdmin.saved') }}</span>
          <span v-else-if="dirty && !proposed" role="status">{{ t('recAdmin.invalid') }}</span>
        </div>
        <div :class="$style.section">
          <h2>{{ t('recAdmin.schedule') }}</h2>
          <p>{{ t('recAdmin.serverZone', { zone: source.server_timezone }) }}</p>
          <div :class="$style.cards">
            <RecommendationScheduleCard v-for="rule in draft.rules" :key="rule.kind" :model-value="rule" :disabled="busy" :timezone="source.server_timezone" :server-time="source.server_time" :timing="source.timing[rule.kind]" />
          </div>
        </div>
        <UiDisclosure :label="t('recAdmin.generation')" open>
          <div :class="$style.fields">
            <label for="rec-custom">{{ t('recAdmin.custom') }}</label>
            <UiSwitch id="rec-custom" v-model="draft.custom" :label="t('recAdmin.custom')" :disabled="busy" />
            <div :class="$style['field-grid']">
              <UiField v-for="key in generationKeys" :id="`rec-policy-${key}`" :key="key" v-model="draft.generation[key]" :disabled="busy || !draft.custom" :max-length="3" :label="`${t(`recAdmin.policy.${key}`)} (${limits[key][0]}–${limits[key][1]})`" />
            </div>
          </div>
        </UiDisclosure>
        <UiDisclosure :label="t('recAdmin.resources')">
          <div :class="$style.fields">
            <p>{{ t('recAdmin.priority') }}</p>
            <div :class="$style['field-grid']">
              <UiField id="rec-workers" v-model="draft.workers" :label="t('recAdmin.workers')" :max-length="1" :disabled="busy" />
              <UiField id="rec-pause" v-model="draft.pause" :label="t('recAdmin.pause')" :max-length="5" :disabled="busy" />
              <UiField id="rec-recording" v-model="draft.recording" :label="t('recAdmin.recordingExpiry')" :max-length="2" :disabled="busy" />
              <UiField id="rec-artist" v-model="draft.artist" :label="t('recAdmin.artistExpiry')" :max-length="2" :disabled="busy" />
            </div>
          </div>
        </UiDisclosure>
        <UiDisclosure :label="t('recAdmin.channels')">
          <dl :class="$style.channels">
            <div v-for="key in (['catalog', 'catalog_signals', 'embedding_signals', 'embeat_model'] as const)" :key="key">
              <dt>{{ t(`recAdmin.channel.${key}`) }}</dt>
              <dd>{{ t(`recAdmin.state.${source.channels[key]}`) }}</dd>
            </div>
            <div v-for="key in (['catalog_allowed', 'local_import_allowed'] as const)" :key="key">
              <dt>{{ t(`recAdmin.channel.${key}`) }}</dt>
              <dd>{{ t(source.channels[key] ? 'recAdmin.allowed' : 'recAdmin.notAllowed') }}</dd>
            </div>
          </dl>
        </UiDisclosure>
      </form>
      <UiModal v-if="confirmReset" :aria-label="t('recAdmin.reset')" @close="confirmReset = false">
        <h2>{{ t('recAdmin.reset') }}</h2>
        <p>{{ t('recAdmin.resetBody') }}</p>
        <div :class="$style.actions">
          <UiButton autofocus @click="confirmReset = false">
            {{ t('recAdmin.cancel') }}
          </UiButton>
          <UiButton @click="submit({ action: 'reset', version: source.version })">
            {{ t('recAdmin.resetConfirm') }}
          </UiButton>
        </div>
      </UiModal>
    </template>
    <UiPanel v-else>
      <p v-if="busy" role="status">
        {{ t('recAdmin.loading') }}
      </p>
      <UiButton v-else-if="error !== 'denied'" @click="load">
        {{ t('recAdmin.reload') }}
      </UiButton>
    </UiPanel>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.page, .form, .section, .fields {
  display: grid;
  gap: var(--space-md);
  min-inline-size: 0;
}

.page {
  max-inline-size: 70rem;
}

.section {
  gap: var(--space-sm);
}

.page :is(h2, p, dl, dd) {
  margin: 0;
}

.lead, .section p, .fields p {
  color: var(--color-text-secondary);
}

.error {
  color: var(--color-error);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}

.save-bar {
  position: sticky;
  z-index: 1;
  inset-block-start: 0;
  padding-block: var(--space-xs);
  background: var(--workspace-surface, var(--color-surface));
}

.cards, .field-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 20rem), 1fr));
  gap: var(--space-sm);
}

.channels {
  display: grid;
  gap: var(--space-xs);
}

.channels > div {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 12rem), 1fr));
  gap: var(--space-xs);
}

.channels dd {
  @include type.text-weight(semibold);
}
</style>
