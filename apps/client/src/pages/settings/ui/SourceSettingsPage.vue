<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { MusicProvider, SourceAction, SourcePolicies, SourceSettingsRow, SourceSettingsSnapshot } from '../../../shared/platform'
import { ArrowDown, ArrowUp } from '@lucide/vue'
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { probeMusicProvider, readMusicSources, saveMusicSources } from '../../../shared/platform'
import { UiButton, UiPanel, UiSkeleton, UiSwitch } from '../../../shared/ui'
import { actions, choice, moveSource, orderedProviders, supportsChoice } from '../model/musicSourceOrder'

defineProps<{ canStorage?: boolean }>()
defineEmits<{ openStorage: [] }>()

const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const snapshot = ref<SourceSettingsSnapshot>()
const initial = (): SourcePolicies => ({ playback: {}, download: {} })
const draft = ref<SourcePolicies>(initial())
const loading = ref(true)
const saving = ref(false)
const checking = ref<MusicProvider>()
const message = ref('')
const errorMessage = ref(false)
let generation = 0

const dirty = computed(() => snapshot.value !== undefined
  && JSON.stringify(draft.value) !== JSON.stringify(snapshot.value.policy))
const disabled = computed(() => saving.value || checking.value !== undefined)
const rows = computed(() => snapshot.value?.providers ?? [])
const orders = computed(() => ({
  playback: orderedProviders(rows.value, draft.value, 'playback'),
  download: orderedProviders(rows.value, draft.value, 'download'),
}))

function report(text: string, failed = false) {
  message.value = text
  errorMessage.value = failed
}

function messageFor(error: unknown) {
  if (error === 'SOURCE_SETTINGS_PROFILE') return t('sources.profileChanged')
  if (error === 'SOURCE_SETTINGS_COOLDOWN') return t('sources.cooldown')
  if (error === 'SOURCE_SETTINGS_DISABLED') return t('sources.checkDisabled')
  if (error === 'SOURCE_SETTINGS_UNSUPPORTED') return t('sources.unsupported')
  return t('sources.error')
}

function initialize(value: SourceSettingsSnapshot) {
  snapshot.value = value
  // No Vue proxies are passed to structuredClone.
  draft.value = {
    playback: { ...value.policy.playback },
    download: { ...value.policy.download },
  }
}

async function load() {
  const stamp = ++generation
  loading.value = true
  report('')
  try {
    const value = await readMusicSources()
    if (generation === stamp) initialize(value)
  }
  catch (error) {
    if (generation === stamp) report(messageFor(error), true)
  }
  finally {
    if (generation === stamp) loading.value = false
  }
}

function toggle(source: MusicProvider, action: SourceAction, enabled: boolean) {
  draft.value = { ...draft.value, [action]: {
    ...draft.value[action], [source]: { ...choice(draft.value, source, action), enabled },
  } }
  report('')
}

function move(source: MusicProvider, action: SourceAction, direction: -1 | 1) {
  draft.value = moveSource(rows.value, draft.value, action, source, direction)
  report(t('sources.moved', { position: orders.value[action].indexOf(source) + 1 }))
}

async function save() {
  if (!snapshot.value || disabled.value || (!dirty.value && !snapshot.value.invalid_policy)) return
  const stamp = generation
  saving.value = true
  report('')
  try {
    const result = await saveMusicSources(snapshot.value.scope_token, draft.value)
    if (generation === stamp) {
      initialize(result)
      report(t('sources.saved'))
    }
  }
  catch (error) {
    if (generation === stamp) report(messageFor(error), true)
  }
  finally {
    if (generation === stamp) saving.value = false
  }
}

function canProbe(row: SourceSettingsRow) {
  const source = row.definition.source
  const policy = snapshot.value?.policy
  return source !== null && row.check_supported && !!policy && actions.some(action => choice(policy, source, action).enabled)
}

async function probe(row: SourceSettingsRow) {
  const source = row.definition.source
  if (!source || !snapshot.value || disabled.value || !canProbe(row)) return
  const stamp = generation
  checking.value = source
  report('')
  try {
    const result = await probeMusicProvider(snapshot.value.scope_token, source)
    if (generation === stamp) snapshot.value = result
  }
  catch (error) {
    if (generation === stamp) report(messageFor(error), true)
  }
  finally {
    if (generation === stamp) checking.value = undefined
  }
}

function observed(row: SourceSettingsRow) {
  return snapshot.value?.observed_domains.filter(domain => domain.provider === row.definition.id) ?? []
}

function date(seconds: number) {
  return new Date(seconds * 1000).toLocaleString(locale.value)
}

onMounted(() => { void load() })
onBeforeUnmount(() => { generation++ })
</script>

<template>
  <div :class="$style.page" :aria-busy="loading || saving">
    <p>{{ t('sources.description') }}</p>
    <template v-if="loading">
      <UiSkeleton />
      <p role="status">
        {{ t('sources.loading') }}
      </p>
    </template>
    <template v-else-if="!snapshot">
      <p role="alert">
        {{ message }}
      </p>
      <UiButton id="music-sources-retry" @click="load">
        {{ t('sources.retry') }}
      </UiButton>
    </template>
    <template v-else>
      <UiPanel v-if="canStorage" :class="$style.storage">
        <h2>{{ t('settingsStorage') }}</h2>
        <p>{{ t('sources.storageSeparate') }}</p>
        <UiButton id="source-settings-storage" @click="$emit('openStorage')">
          {{ t('settingsStorage') }}
        </UiButton>
      </UiPanel>
      <p v-if="snapshot.invalid_policy" role="alert">
        {{ t('sources.invalid') }}
      </p>
      <p v-if="rows.length === 0">
        {{ t('sources.empty') }}
      </p>
      <UiPanel v-for="row in rows" :key="row.definition.id" :class="$style.card">
        <h2>{{ t(`sources.names.${row.definition.display_key}`) }}</h2>
        <p>{{ t('sources.runtime', { value: t(`sources.runtimes.${row.definition.runtime}`) }) }}</p>
        <dl :class="$style.capabilities">
          <template v-for="platform in (['windows', 'storage', 'android'] as const)" :key="platform">
            <dt>{{ t(`sources.platforms.${platform}`) }}</dt>
            <dd>{{ row.definition[platform].map(capability => t(`sources.roles.${capability}`)).join(', ') || t('sources.unsupported') }}</dd>
          </template>
        </dl>
        <p v-if="!row.definition.default_automatic">
          {{ row.definition.source ? t('sources.existingOnly') : t('sources.manualOnly') }}
        </p>
        <template v-if="row.definition.source">
          <template v-for="action in actions" :key="action">
            <div v-if="supportsChoice(row, action)" :class="$style.control">
              <span>{{ t(`sources.actions.${action}`) }}</span>
              <UiSwitch
                :id="`source-${row.definition.id}-${action}`"
                :model-value="choice(draft, row.definition.source, action).enabled"
                :label="`${t(`sources.names.${row.definition.id}`)}: ${t(`sources.actions.${action}`)}`"
                :disabled="disabled"
                @update:model-value="toggle(row.definition.source!, action, $event)"
              />
              <span>{{ t('sources.position', { position: orders[action].indexOf(row.definition.source) + 1 }) }}</span>
              <div :class="$style.reorder">
                <UiButton
                  :id="`source-${row.definition.id}-${action}-up`" variant="ghost"
                  :aria-label="t('sources.up', { source: t(`sources.names.${row.definition.id}`), mode: t(`sources.actions.${action}`) })"
                  :disabled="disabled || orders[action].indexOf(row.definition.source) <= 0"
                  @click="move(row.definition.source!, action, -1)"
                >
                  <ArrowUp :size="16" aria-hidden="true" />
                </UiButton>
                <UiButton
                  :id="`source-${row.definition.id}-${action}-down`" variant="ghost"
                  :aria-label="t('sources.down', { source: t(`sources.names.${row.definition.id}`), mode: t(`sources.actions.${action}`) })"
                  :disabled="disabled || orders[action].indexOf(row.definition.source) >= orders[action].length - 1"
                  @click="move(row.definition.source!, action, 1)"
                >
                  <ArrowDown :size="16" aria-hidden="true" />
                </UiButton>
              </div>
            </div>
          </template>
        </template>
        <details :class="$style.domains">
          <summary>{{ t('sources.domains') }}</summary>
          <h3>{{ t('sources.declared') }}</h3>
          <p>{{ t('sources.declaredNote') }}</p>
          <ul v-if="row.definition.declared_domains.length">
            <li v-for="domain in row.definition.declared_domains" :key="`${domain.pattern}:${domain.role}`">
              <code>{{ domain.pattern }}</code> · {{ t(`sources.roles.${domain.role}`) }} · {{ t(`sources.admission.${domain.admission}`) }}
            </li>
          </ul>
          <p v-else>
            {{ t('sources.noDomains') }}
          </p>
          <h3>{{ t('sources.observed') }}</h3>
          <p>{{ t(`sources.coverage.${row.definition.observation_coverage}`) }}</p>
          <ul v-if="observed(row).length">
            <li v-for="domain in observed(row)" :key="`${domain.hostname}:${domain.role}`">
              <code>{{ domain.hostname }}</code> · {{ t(`sources.roles.${domain.role}`) }} · {{ date(domain.observed_at_unix_seconds) }}
            </li>
          </ul>
          <p v-else>
            {{ t('sources.noObservation') }}
          </p>
        </details>
        <div v-if="row.check_supported" :class="$style.diagnostics">
          <UiButton :id="`source-check-${row.definition.id}`" variant="ghost" :disabled="disabled || !canProbe(row)" @click="probe(row)">
            {{ checking === row.definition.source ? t('sources.checking') : t('sources.check') }}
          </UiButton>
          <p v-if="row.last_check" role="status">
            {{ t(`sources.probe.${row.last_check.state}`) }} · {{ date(row.last_check.checked_at_unix_seconds) }}
          </p>
          <p v-else>
            {{ canProbe(row) ? t('sources.checkNote') : t('sources.checkDisabled') }}
          </p>
          <p v-if="row.last_search_error">
            {{ t('sources.lastError', { reason: t(`sources.errors.${row.last_search_error}`) }) }}
          </p>
        </div>
      </UiPanel>
      <div :class="$style.footer">
        <UiButton id="reset-music-sources" variant="ghost" :disabled="disabled" @click="draft = initial()">
          {{ t('sources.defaults') }}
        </UiButton>
        <UiButton id="save-music-sources" variant="primary" :disabled="disabled || (!dirty && !snapshot.invalid_policy)" @click="save">
          {{ t('sources.save') }}
        </UiButton>
        <p :role="errorMessage ? 'alert' : 'status'">
          {{ message }}
        </p>
      </div>
    </template>
  </div>
</template>

<style module lang="scss">
.page,
.card,
.storage,
.diagnostics {
  display: grid;
  gap: var(--space-sm);
}

.page {
  max-inline-size: 58rem;
  gap: var(--space-md);
}

.page p,
.page dl,
.page h2,
.page h3 {
  margin-block: 0;
}

.card p,
.storage p {
  color: var(--color-text-secondary);
}

.capabilities {
  display: grid;
  grid-template-columns: max-content minmax(0, 1fr);
  gap: var(--space-xs) var(--space-md);
}

.capabilities dd {
  margin-inline-start: 0;
}

.control,
.footer,
.reorder {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs) var(--space-sm);
  align-items: center;
}

.domains {
  padding-block: var(--space-xs);
  overflow-wrap: anywhere;
}

.domains summary {
  cursor: pointer;
}

.domains h3 {
  margin-block-start: var(--space-sm);
}

.storage button,
.diagnostics button {
  justify-self: start;
}
</style>
