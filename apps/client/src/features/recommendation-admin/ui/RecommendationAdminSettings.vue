<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecommendationSettings, RecommendationSettingsChange } from '../../../shared/platform'
import type { Draft } from '../model/form'
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { readRecommendationSettings, requiresProfileRefresh, saveRecommendationSettings } from '../../../shared/platform'
import { UiButton, UiDisclosure, UiField, UiModal, UiPanel, UiSwitch } from '../../../shared/ui'
import { changeFromDraft, radioGenerationKeys, ruleGenerationKeys, toDraft } from '../model/form'
import RecommendationDiagnostics from "./RecommendationDiagnostics.vue"
import RecommendationManualJobs from './RecommendationManualJobs.vue'
import RecommendationPolicyFields from './RecommendationPolicyFields.vue'
import RecommendationScheduleCard from './RecommendationScheduleCard.vue'

const emit = defineEmits<{ expired: []; openCollection: [kind: 'daily_mix' | 'weekly_releases', id: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const source = ref<RecommendationSettings>()
const draft = ref<Draft>()
const busy = ref(false)
const confirmReset = ref(false)
const saved = ref(false)
const headerAction = ref<HTMLElement>()
const selectedSchedule = ref<Draft['rules'][number]['kind']>('daily_mix')
const manualJobs = ref<InstanceType<typeof RecommendationManualJobs>>()
const error = ref<'offline' | 'conflict' | 'denied' | 'invalid' | 'error' | 'refreshFailed'>()
const proposed = computed(() => source.value && draft.value && changeFromDraft(draft.value, source.value.version))
const dirty = computed(() => source.value && draft.value && JSON.stringify(draft.value) !== JSON.stringify(toDraft(source.value)))
const isRadio = (rule: Draft['rules'][number]) => rule.kind === 'radio_recording' || rule.kind === 'radio_artist'
const preparation = computed(() => draft.value?.rules.find(rule => rule.kind === 'prepare'))
const collectionRules = computed(() => draft.value?.rules.filter(rule => rule.kind !== 'prepare' && !isRadio(rule)) ?? [])
const radioRules = computed(() => draft.value?.rules.filter(isRadio) ?? [])
let alive = true
let pending: { fingerprint: string; id: string } | undefined
onBeforeUnmount(() => { alive = false })
onMounted(async () => {
  await nextTick()
  headerAction.value = document.getElementById('recommendation-header-action') ?? undefined
  void load()
})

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
    headerAction.value = document.getElementById('recommendation-header-action') ?? undefined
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
        <div :class="$style['schedule-layout']">
          <nav :class="$style['schedule-nav']" :aria-label="t('recAdmin.schedule')">
            <h2>{{ t('recAdmin.schedule') }}</h2>
            <button v-for="rule in collectionRules" :key="rule.kind" type="button" :class="$style['schedule-picker']" :aria-pressed="selectedSchedule === rule.kind" :data-schedule-select="rule.kind" @click="selectedSchedule = rule.kind">
              <strong>{{ t(`recAdmin.rule.${rule.kind}`) }}</strong>
              <span>{{ rule.local_time || source.server_time }} · {{ rule.enabled ? t('recAdmin.automatic') : '—' }}</span>
            </button>
          </nav>
          <section :class="[$style.section, $style.general]" aria-labelledby="rec-general-heading">
            <h2 id="rec-general-heading">
              {{ t('recAdmin.general') }}
            </h2>
            <UiPanel :class="$style.options">
              <div :class="$style.fields">
                <UiField id="rec-zone" :model-value="draft.timezone ?? ''" :label="t('recAdmin.zone')" :placeholder="source.server_timezone" :max-length="64" :disabled="busy" @update:model-value="draft.timezone = $event" />
                <p>{{ t('recAdmin.serverZone', { zone: source.server_timezone }) }}</p>
                <p v-if="draft.timezone === null">
                  {{ t('recAdmin.mixedZones') }}
                  <UiButton variant="ghost" :disabled="busy" @click="draft.timezone = ''">
                    {{ t('recAdmin.useServerZone') }}
                  </UiButton>
                </p>
              </div>
              <div :class="$style['option-row']">
                <div>
                  <label for="rec-custom">{{ t('recAdmin.custom') }}</label>
                  <p>{{ t('recAdmin.customHelp') }}</p>
                </div>
                <UiSwitch id="rec-custom" v-model="draft.custom" :label="t('recAdmin.custom')" :disabled="busy" />
              </div>
            </UiPanel>
          </section>
          <section :class="[$style.section, $style.collection]" aria-labelledby="rec-collection-heading">
            <h2 id="rec-collection-heading">
              {{ t('recAdmin.schedule') }}
            </h2>
            <div :class="$style.cards">
              <RecommendationScheduleCard v-for="rule in collectionRules" :key="rule.kind" :class="selectedSchedule !== rule.kind && $style['schedule-unselected']" :model-value="rule" :disabled="busy" :timezone="rule.timezone || source.server_timezone" :server-time="source.server_time" :timing="source.timing[rule.kind]">
                <RecommendationPolicyFields
                  v-if="ruleGenerationKeys[rule.kind]?.length" v-model="draft.generation"
                  :fields="ruleGenerationKeys[rule.kind] ?? []" :disabled="busy || !draft.custom"
                />
              </RecommendationScheduleCard>
            </div>
          </section>
          <section :class="[$style.section, $style.radio]" aria-labelledby="rec-radio-heading">
            <h2 id="rec-radio-heading">
              {{ t('recAdmin.radioSettings') }}
            </h2>
            <UiPanel :class="$style.options">
              <div :class="$style['group-intro']">
                <h3>{{ t('recAdmin.radioPolicyTitle') }}</h3>
                <p>{{ t('recAdmin.sharedRadioPolicy') }}</p>
              </div>
              <RecommendationPolicyFields v-model="draft.generation" :fields="radioGenerationKeys" :disabled="busy || !draft.custom" />
            </UiPanel>
            <div :class="$style.cards">
              <RecommendationScheduleCard v-for="rule in radioRules" :key="rule.kind" :model-value="rule" :disabled="busy" :timezone="rule.timezone || source.server_timezone" :server-time="source.server_time" :timing="source.timing[rule.kind]">
                <UiField v-if="rule.kind === 'radio_recording'" id="rec-recording" v-model="draft.recording" :label="t('recAdmin.recordingExpiry')" :max-length="2" :disabled="busy" />
                <UiField v-else id="rec-artist" v-model="draft.artist" :label="t('recAdmin.artistExpiry')" :max-length="2" :disabled="busy" />
              </RecommendationScheduleCard>
            </div>
          </section>
        </div>
        <UiDisclosure :label="t('recAdmin.resources')">
          <div :class="$style.fields">
            <p>{{ t('recAdmin.priority') }}</p>
            <div :class="$style['field-grid']">
              <UiField id="rec-workers" v-model="draft.workers" :label="t('recAdmin.workers')" :max-length="1" :disabled="busy" />
              <UiField id="rec-pause" v-model="draft.pause" :label="t('recAdmin.pause')" :max-length="5" :disabled="busy" />
            </div>
            <RecommendationScheduleCard
              v-if="preparation" :model-value="preparation" :disabled="busy" :timezone="preparation.timezone || source.server_timezone"
              :server-time="source.server_time" :timing="source.timing.prepare"
            />
          </div>
        </UiDisclosure>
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
      </form>
      <Teleport v-if="headerAction" :to="headerAction">
        <UiButton variant="ghost" @click="manualJobs?.open()">
          {{ t('recManual.title') }}
        </UiButton>
      </Teleport>
      <RecommendationManualJobs ref="manualJobs" @open-collection="(kind, id) => emit('openCollection', kind, id)" />
      <RecommendationDiagnostics />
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

.page, .form, .section, .fields, .options, .cards, .group-intro {
  display: grid;
  min-inline-size: 0;
}

.page, .section, .cards {
  gap: var(--space-sm);
}

.page {
  max-inline-size: 55rem;
}

.form {
  gap: var(--space-lg);
}

.fields, .group-intro {
  gap: var(--space-xs);
}

.options {
  gap: var(--space-md);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
}

.page :is(h2, h3, p) {
  margin: 0;
}

.section h2 {
  @include type.text-heading(section);
}

.group-intro h3, .option-row label {
  @include type.text-style(body);
  @include type.text-weight(semibold);
}

.lead, .section p, .fields p {
  color: var(--color-text-secondary);
}

.section p, .fields p {
  @include type.text-style(secondary);
}

.error {
  color: var(--color-error);
}

.actions, .option-row {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
}

.actions {
  flex-wrap: wrap;
}

.option-row {
  justify-content: space-between;
  padding-block-start: var(--space-sm);
  border-block-start: var(--border-width) solid var(--color-border);
}

.option-row > div {
  min-inline-size: 0;
}

.save-bar {
  position: sticky;
  z-index: 1;
  inset-block-start: 0;
  padding-block: var(--space-xs);
  border-block-end: var(--border-width) solid var(--color-border);
  background: var(--workspace-surface, var(--color-surface));
}

.field-grid {
  display: flex;
  flex-wrap: wrap;
  align-items: end;
  gap: var(--space-sm);
}

.field-grid > div {
  flex: 1 1 12rem;
  min-inline-size: 0;
  max-inline-size: 18rem;
}

.schedule-layout {
  display: grid;
  gap: var(--space-lg);
}

:global(:root[data-ambient-desktop]) .page {
  max-inline-size: none;
}

:global(:root[data-ambient-desktop]) .schedule-layout {
  grid-template-columns: minmax(0, 1fr) minmax(0, 1.25fr);
  grid-template-areas: "nav collection" "general collection" "radio radio";
  align-items: start;
  gap: 20px;
}

.schedule-nav {
  display: none;
  gap: var(--space-xs);
  min-inline-size: 0;
}

:global(:root[data-ambient-desktop]) .schedule-nav {
  display: grid;
  grid-area: nav;
}

.schedule-picker {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: 8px;
  min-inline-size: 0;
  padding: 8px 12px;
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);
  cursor: pointer;

  @include type.text-align-start;
}

.schedule-picker span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.schedule-picker[aria-pressed='true'] {
  border-color: var(--color-accent);
  background: var(--color-selected);
}

:global(:root[data-ambient-desktop]) .general {
  grid-area: general;
}

:global(:root[data-ambient-desktop]) .collection {
  grid-area: collection;
}

:global(:root[data-ambient-desktop]) .radio {
  grid-area: radio;
}

:global(:root[data-ambient-desktop]) .schedule-unselected {
  display: none;
}

:global(:root[data-ambient-desktop]) .save-bar {
  position: static;
  background: transparent;
  border-block-end: 0;
  border-block-start: 1px solid var(--color-panel-border);
  flex-direction: row-reverse;
  justify-content: flex-start;
  padding: var(--space-md) 0;
}

@container (max-width: 850px) {
  :global(:root[data-ambient-desktop]) .schedule-layout {
    grid-template-columns: minmax(0, 1fr);
    grid-template-areas: "general" "collection" "radio";
  }

  :global(:root[data-ambient-desktop]) .schedule-nav {
    display: none;
  }

  :global(:root[data-ambient-desktop]) .schedule-unselected {
    display: grid;
  }
}

@media (width <= 46rem) {
  :global(:root[data-ambient-desktop]) .schedule-layout {
    grid-template-columns: minmax(0, 1fr);
    grid-template-areas: "general" "collection" "radio";
  }

  :global(:root[data-ambient-desktop]) .schedule-nav {
    display: none;
  }

  :global(:root[data-ambient-desktop]) .schedule-unselected {
    display: grid;
  }
}
</style>
