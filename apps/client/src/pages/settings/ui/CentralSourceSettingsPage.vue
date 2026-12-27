<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CentralSourceId, CentralSourceOperation, CentralSourcePolicy } from '../../../shared/platform'
import { Disc3, Download, Headphones, Image, Mic2 } from '@lucide/vue'
import { computed, onBeforeUnmount, onMounted, ref, shallowRef } from 'vue'
import { useI18n } from 'vue-i18n'
import { readCentralSourcePolicy, requiresProfileRefresh, writeCentralSourcePolicy } from '../../../shared/platform'
import { UiButton, UiSkeleton } from '../../../shared/ui'
import { centralOperations, effectiveRows, initializeSourceDraft, moveCentralSource, replaceCentralRule, saveSourceDraft } from '../model/centralSourcePolicy'
import CentralSourceDetails from './CentralSourceDetails.vue'
import HitmosMirrors from './HitmosMirrors.vue'
import SourcePriorityList from './SourcePriorityList.vue'

const emit = defineEmits<{ expired: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const source = shallowRef<CentralSourcePolicy>()
const desktop = document.documentElement.hasAttribute('data-ambient-desktop')
const operationIcons = { playback: Headphones, download: Download, metadata: Disc3, artwork: Image, lyrics: Mic2 }
const operationGroups: { name: string; items: readonly CentralSourceOperation[] }[] = desktop
  ? [{ name: 'primary', items: ['playback', 'download'] }, { name: 'secondary', items: ['metadata', 'artwork', 'lyrics'] }]
  : [{ name: 'default', items: centralOperations }]
const draft = shallowRef(initializeSourceDraft({ version: 0, rules: [], registry: [], effective: [] }))
const busy = ref(false)
const saved = ref(false)
const moveNotice = ref('')
const error = ref<'offline' | 'conflict' | 'denied' | 'invalid' | 'error' | 'refreshFailed'>()
const mirrors = ref<string[]>([])
const proposed = computed(() => {
  if (!source.value) return undefined
  const change = saveSourceDraft(source.value, draft.value)
  if (source.value.hitmos_hosts && JSON.stringify(mirrors.value) !== JSON.stringify(source.value.hitmos_mirrors))
    return { ...change, hitmos_mirrors: mirrors.value }
  return change
})
const dirty = computed(() => source.value && (proposed.value?.hitmos_mirrors !== undefined
  || JSON.stringify(proposed.value?.rules) !== JSON.stringify(source.value.rules)))
let alive = true
let pending: { payload: string; id: string } | undefined
onBeforeUnmount(() => { alive = false })
onMounted(load)

function install(snapshot: CentralSourcePolicy) {
  source.value = snapshot
  mirrors.value = snapshot.hitmos_mirrors ?? []
  draft.value = initializeSourceDraft(snapshot)
  pending = undefined
}

function handle(reason: unknown) {
  const code = String(reason)
  if (requiresProfileRefresh(reason) || code.includes('AUTH_FORBIDDEN')) {
    source.value = undefined
    pending = undefined
    error.value = 'denied'
    emit('expired')
  } else if (code.includes('SYNC_CONFLICT')) {
    error.value = 'conflict'
  } else if (code.includes('VALIDATION')) {
    error.value = 'invalid'
  } else {
    error.value = code.includes('SERVER_UNREACHABLE') ? 'offline' : 'error'
  }
}

async function load() {
  if (busy.value) return
  busy.value = true
  error.value = undefined
  saved.value = false
  try {
    const response = await readCentralSourcePolicy()
    if (alive) install(response)
  } catch (reason) {
    if (alive) handle(reason)
  } finally {
    if (alive) busy.value = false
  }
}

async function save() {
  const change = proposed.value
  if (!change || busy.value || !dirty.value || error.value === 'conflict') return
  busy.value = true
  error.value = undefined
  saved.value = false
  moveNotice.value = ''
  const payload = JSON.stringify(change)
  if (pending?.payload !== payload) pending = { payload, id: crypto.randomUUID() }
  let committed = false
  try {
    await writeCentralSourcePolicy(change, pending.id)
    committed = true
    if (!alive) return
    pending = undefined
    const response = await readCentralSourcePolicy()
    if (!alive) return
    install(response)
    saved.value = true
  } catch (reason) {
    if (!alive) return
    handle(reason)
    if (committed && error.value !== 'denied') {
      source.value = undefined
      error.value = 'refreshFailed'
    }
  } finally {
    if (alive) busy.value = false
  }
}

function rows(operation: CentralSourceOperation) {
  return source.value ? effectiveRows(source.value, draft.value, operation) : []
}

function priorityRows(operation: CentralSourceOperation) {
  return rows(operation).map((rule) => {
    const effective = source.value?.effective.find(row => row.operation === operation && row.source === rule.source)
    const configured = source.value?.rules.find(row => row.operation === operation && row.source === rule.source)
    return {
      source: rule.source,
      name: t(`sources.names.${rule.source}`),
      enabled: rule.enabled,
      note: !rule.enabled && configured?.enabled === false ? t('centralSources.deniedByPolicy')
        : effective?.enabled === false && operation !== 'playback' && operation !== 'download' && configured?.enabled !== false
          ? t('centralSources.notAvailable') : undefined,
    }
  })
}

function toggle(operation: CentralSourceOperation, id: CentralSourceId, enabled: boolean) {
  const row = rows(operation).find(row => row.source === id)
  if (!row) return
  draft.value = replaceCentralRule(draft.value, { ...row, enabled })
  saved.value = false
}

function move(operation: CentralSourceOperation, id: CentralSourceId, offset: number) {
  if (!source.value) return
  draft.value = moveCentralSource(source.value, draft.value, operation, id, offset)
  saved.value = false
  const position = rows(operation).findIndex(row => row.source === id) + 1
  if (position > 0) moveNotice.value = t('sources.moved', { position })
}
</script>

<template>
  <section :class="$style.page" :aria-label="t('centralSources.title')" :aria-busy="busy">
    <p v-if="!desktop" :class="$style.lead">
      {{ t('centralSources.description') }}
    </p>
    <p v-if="error" role="alert" :class="$style.error">
      {{ t(`centralSources.${error}`) }}
    </p>
    <template v-if="source">
      <form :class="$style.form" @submit.prevent="save">
        <div :class="$style.toolbar">
          <template v-if="desktop">
            <h2>{{ t('centralSources.generalRules') }}</h2>
            <p :class="$style.description">
              {{ t('centralSources.description') }}
            </p>
          </template>
          <p role="status">
            {{ saved ? t('sources.saved') : moveNotice || (dirty ? t('sources.unsaved') : t('centralSources.scope')) }}
          </p>
          <UiButton v-if="error === 'conflict'" id="reload-central-source-policy" :disabled="busy" @click="load">
            {{ t('centralSources.discardAndReload') }}
          </UiButton>
          <UiButton id="save-central-source-policy" type="submit" variant="primary" :disabled="busy || !dirty || error === 'conflict'">
            {{ busy ? t('centralSources.wait') : t('centralSources.save') }}
          </UiButton>
        </div>
        <div v-for="group in operationGroups" :key="group.name" :class="[$style.group, $style[group.name]]">
          <SourcePriorityList
            v-for="operation in group.items" :key="operation" prefix="central-source" :action="operation" heading="h2"
            :label="t(`centralSources.operations.${operation}`)" :rows="priorityRows(operation)"
            :disabled="busy || error === 'conflict'"
            @toggle="(id, enabled) => toggle(operation, id, enabled)" @move="(id, offset) => move(operation, id, offset)"
          >
            <template v-if="desktop" #icon>
              <component :is="operationIcons[operation]" :size="22" aria-hidden="true" />
            </template>
          </SourcePriorityList>
        </div>
        <HitmosMirrors
          v-if="source.hitmos_hosts" v-model="mirrors" :hosts="source.hitmos_hosts"
          :disabled="busy || error === 'conflict'" @update:model-value="saved = false"
        />
      </form>
      <CentralSourceDetails :registry="source.registry" />
    </template>
    <UiSkeleton v-else-if="busy" />
    <UiButton v-else-if="error && error !== 'denied'" id="reload-central-source-policy" @click="load">
      {{ t('sources.retry') }}
    </UiButton>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.page,
.form {
  display: grid;
  gap: var(--space-md);
  min-inline-size: 0;
}

.form {
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 20rem), 1fr));
}

.lead,
.toolbar p {
  @include type.text-style(secondary);

  margin: 0;
  color: var(--color-text-secondary);
}

.toolbar {
  grid-column: 1 / -1;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}

.toolbar p {
  flex: 1 1 12rem;
}

.error {
  margin: 0;
  color: var(--color-error);
}

.group {
  display: contents;
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .page {
    container-type: inline-size;
  }

  :global(:root[data-ambient-desktop]) .form {
    grid-template-columns: minmax(0, 1fr) minmax(0, calc((100% - 36px) / 3));
    grid-template-rows: auto 1fr;
    align-items: start;
    gap: 18px;
  }

  :global(:root[data-ambient-desktop]) .group {
    display: grid;
    gap: 18px;
    min-inline-size: 0;
  }

  :global(:root[data-ambient-desktop]) .primary {
    grid-row: 1;
    grid-column: 1;
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  :global(:root[data-ambient-desktop]) .secondary {
    grid-row: 1 / 3;
    grid-column: 2;
  }

  :global(:root[data-ambient-desktop]) .toolbar {
    grid-column: 1;
    grid-row: 2;
    min-block-size: 182px;
    padding: 22px 24px;
    border: 1px solid var(--glass-border);
    border-radius: var(--radius-panel);
    background: var(--glass-fill);
  }

  :global(:root[data-ambient-desktop]) .toolbar h2 {
    flex-basis: 100%;
    margin: 0;

    @include type.text-style(section);
    @include type.text-weight(extra-bold);
  }

  :global(:root[data-ambient-desktop]) .toolbar .description {
    flex-basis: 100%;

    @include type.text-style(body);
  }
}

@container (width < 1000px) {
  :global(:root[data-ambient-desktop]) .form {
    grid-template-columns: minmax(0, 1fr);
  }

  :global(:root[data-ambient-desktop]) .primary,
  :global(:root[data-ambient-desktop]) .secondary,
  :global(:root[data-ambient-desktop]) .toolbar {
    grid-column: 1;
    grid-row: auto;
  }
}

@container (width < 550px) {
  :global(:root[data-ambient-desktop]) .primary {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
