<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { SourceOrigin, SourceStatistics } from '../../../shared/platform'
import { RefreshCw } from '@lucide/vue'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readSourceStatistics, readStorageSourceStatistics } from '../../../shared/platform'
import { UiButton, UiDisclosure, UiIconButton } from '../../../shared/ui'

const props = defineProps<{ scopeToken: string; canStorage?: boolean; defaultOpen?: boolean }>()
const { locale, t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const local = ref<SourceStatistics>()
const storage = ref<SourceStatistics | null>()
const opened = ref(false)
const busy = ref(false)
const failed = ref(false)
const storageFailed = ref(false)
let request = 0

const number = computed(() => new Intl.NumberFormat(locale.value))
const percent = computed(() => new Intl.NumberFormat(locale.value, { style: 'percent', maximumFractionDigits: 1 }))
const date = computed(() => new Intl.DateTimeFormat(locale.value, { dateStyle: 'short', timeStyle: 'short' }))
const inventories = computed(() => [
  sourceInventory('local', local.value),
  sourceInventory('storage', storage.value),
])
function sourceInventory(key: 'local' | 'storage', total: SourceStatistics | null | undefined) {
  const files = total?.files.reduce((sum, row) => sum + row.files, 0) ?? 0
  return { key, total, files }
}

function operations(snapshot: SourceStatistics) {
  return Object.entries(snapshot.operations).flatMap(
    ([provider, rows]) => Object.entries(rows).map(([operation, data]) => ({ provider: provider as SourceOrigin, operation, data })),
  )
}

function name(origin: SourceOrigin) {
  if (origin === 'manual' || origin === 'import' || origin === 'unknown') return t(`sources.stats.${origin}`)
  return t(`sources.names.${origin}`)
}

function bytes(value: number) {
  const units = ['B', 'kB', 'MB', 'GB', 'TB', 'PB'] as const
  const unit = Math.min(units.length - 1, Math.max(0, Math.floor(Math.log10(Math.max(1, value)) / 3)))
  const formatted = new Intl.NumberFormat(locale.value, { maximumFractionDigits: 1 }).format(value / 1000 ** unit)
  return `${formatted} ${units[unit]}`
}

async function refresh() {
  if (!opened.value || busy.value) return
  const stamp = ++request
  busy.value = true
  failed.value = storageFailed.value = false
  const responses = await Promise.allSettled([
    readSourceStatistics(props.scopeToken),
    props.canStorage ? readStorageSourceStatistics() : Promise.resolve(null),
  ])
  if (request !== stamp) return
  const [localResult, storageResult] = responses
  local.value = localResult.status === 'fulfilled' ? localResult.value : undefined
  storage.value = storageResult.status === 'fulfilled' ? storageResult.value : undefined
  failed.value = localResult.status === 'rejected'
  storageFailed.value = storageResult.status === 'rejected'
  busy.value = false
}

function toggle(event: Event) {
  if (!(event.target instanceof HTMLDetailsElement) || event.target !== event.currentTarget) return
  const opening = event.target.open && !opened.value
  opened.value = event.target.open
  // The initial native toggle event can arrive after the mounted refresh.
  if (opening) void refresh()
}

watch(() => [props.scopeToken, props.canStorage], () => {
  request++
  local.value = storage.value = undefined
  busy.value = false
  if (opened.value) void refresh()
})
onMounted(() => {
  if (props.defaultOpen && !opened.value) {
    opened.value = true
    void refresh()
  }
})
onBeforeUnmount(() => { request++ })
</script>

<template>
  <UiDisclosure id="source-statistics" data-source-statistics :data-statistics-expanded="defaultOpen || undefined" :open="defaultOpen || undefined" :label="t('sources.stats.title')" @toggle="toggle">
    <div :class="$style.body" :aria-busy="busy">
      <div :class="$style.header">
        <p :class="{ [$style['description-hidden']]: defaultOpen }">
          {{ t('sources.stats.description') }}
        </p>
        <UiIconButton v-if="defaultOpen" id="refresh-source-statistics" :label="t('sources.stats.refresh')" :disabled="busy" @click="refresh">
          <RefreshCw :size="22" aria-hidden="true" />
        </UiIconButton>
        <UiButton v-else id="refresh-source-statistics" :disabled="busy" @click="refresh">
          {{ t('sources.stats.refresh') }}
        </UiButton>
      </div>
      <p v-if="busy" role="status">
        {{ t('sources.loading') }}
      </p>
      <p v-if="failed" role="alert">
        {{ t('sources.stats.error') }}
      </p>
      <div :class="$style.inventory">
        <section v-for="{ key, total, files } in inventories.filter(item => item.total)" :key="key" :data-inventory-scope="key">
          <h3 :id="`source-inventory-${key}`">
            {{ t(`sources.stats.${key}`) }}
          </h3>
          <div v-if="total && defaultOpen" :class="$style.summary">
            <div><span>{{ t('sources.stats.filesColumn') }}</span><strong>{{ number.format(files) }}</strong></div>
            <div><span>{{ t('sources.stats.sizeColumn') }}</span><strong>{{ bytes(total.files.reduce((sum, row) => sum + row.bytes, 0)) }}</strong></div>
            <div><span>{{ t('sources.stats.manual') }}</span><strong>{{ number.format(total.files.filter(row => row.origin === 'manual').reduce((sum, row) => sum + row.files, 0)) }}</strong></div>
          </div>
          <p v-if="!total?.files.length">
            {{ t('sources.stats.noFiles') }}
          </p>
          <table v-else :class="$style.table" :aria-labelledby="`source-inventory-${key}`">
            <thead>
              <tr>
                <th scope="col">
                  {{ t('sources.stats.sourceColumn') }}
                </th>
                <th scope="col">
                  {{ t('sources.stats.filesColumn') }}
                </th>
                <th scope="col">
                  {{ t('sources.stats.sizeColumn') }}
                </th>
                <th scope="col">
                  {{ t('sources.stats.shareColumn') }}
                </th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="row in total.files" :key="row.origin">
                <th scope="row">
                  {{ name(row.origin) }}
                  <span v-if="defaultOpen && files" :class="$style.share" aria-hidden="true"><span :style="{ width: `${100 * row.files / files}%` }" /></span>
                </th>
                <td>{{ number.format(row.files) }}</td>
                <td>{{ bytes(row.bytes) }}</td>
                <td>
                  {{ files ? percent.format(row.files / files) : '—' }}
                </td>
              </tr>
            </tbody>
          </table>
        </section>
      </div>
      <p v-if="canStorage && storageFailed" role="status">
        {{ t('sources.stats.storageUnavailable') }}
      </p>
      <section v-for="{ key, total } in inventories" v-show="total" :key="`operations-${key}`" :data-operation-scope="key">
        <template v-if="total">
          <h3>{{ t(key === 'local' ? 'sources.stats.operations' : 'sources.stats.storageOperations') }}</h3>
          <p>{{ t(key === 'local' ? 'sources.stats.window' : 'sources.stats.storageWindow', { hours: total.window_hours, limit: number.format(total.event_limit) }) }}</p>
          <p v-if="!operations(total).length">
            {{ t('sources.stats.noOperations') }}
          </p>
          <ul v-else :class="$style.operations">
            <li v-for="{ provider, operation, data } in operations(total)" :key="`${provider}:${operation}`">
              <h4>{{ name(provider) }} · {{ t(`sources.stats.operation.${operation}`) }}</h4>
              <dl>
                <div><dt>{{ t('sources.stats.attempts') }}</dt><dd>{{ number.format(data.attempts) }}</dd></div>
                <div><dt>{{ t('sources.stats.successes') }}</dt><dd>{{ number.format(data.successes) }}</dd></div>
                <div><dt>{{ t('sources.stats.failures') }}</dt><dd>{{ number.format(data.failures) }}</dd></div>
                <div><dt>{{ t('sources.stats.successRate') }}</dt><dd>{{ data.attempts ? percent.format(data.successes / data.attempts) : '—' }}</dd></div>
                <div><dt>{{ t('sources.stats.average') }}</dt><dd>{{ data.mean_ms == null ? '—' : t('sources.stats.elapsed', { ms: number.format(data.mean_ms) }) }}</dd></div>
              </dl>
              <p v-if="data.last_error && data.last_error_at_ms != null" :class="$style.secondary">
                {{ t('sources.stats.lastError', { error: t(`sources.stats.outcome.${data.last_error}`), at: date.format(data.last_error_at_ms) }) }}
              </p>
              <p :class="$style.secondary">
                {{ Object.entries(data.outcomes).map(([outcome, count]) => `${t(`sources.stats.outcome.${outcome}`)}: ${number.format(count)}`).join(' · ') }}
              </p>
            </li>
          </ul>
        </template>
      </section>
    </div>
  </UiDisclosure>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.body, .inventory, .operations, .body section {
  display: grid;
  gap: var(--space-sm);
  min-inline-size: 0;
}

.header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
}

.inventory {
  gap: var(--space-md);
}

.operations {
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 19rem), 1fr));
}

.body :is(p, h3, h4, ul, dl, dd) {
  margin: 0;
}

.body h3 {
  @include type.text-style(section);
}

.body h4 {
  @include type.text-weight(semibold);
}

.body ul {
  padding: 0;
  list-style: none;
}

.body li {
  padding-block: var(--space-xs);
  border-block-start: var(--border-width) solid var(--color-border);
  overflow-wrap: anywhere;
}

.body dl {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: var(--space-xs) var(--space-sm);
}

.table {
  inline-size: 100%;
  table-layout: fixed;
  border-collapse: collapse;
}

.table th, .table td {
  padding-block: var(--space-xs);
  padding-inline: var(--space-xs);
  border-block-end: var(--border-width) solid var(--color-border);
  white-space: nowrap;

  @include type.text-align-end;
  @include type.text-tabular;
}

.table :is(th, td):first-child {
  inline-size: 43%;

  @include type.text-align-start;

  white-space: normal;
  overflow-wrap: anywhere;
}

.table thead th {
  color: var(--color-text-secondary);

  @include type.text-style(compact);
}

.operations li {
  display: grid;
  align-content: start;
  gap: var(--space-xs);
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
}

.body dt, .secondary {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.summary {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 16px;
  padding-block: 0 8px;
}

.summary div {
  display: grid;
  gap: 6px;
}

.summary span {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.summary strong {
  @include type.text-style(title);
  @include type.text-weight(extra-bold);
}

.share {
  display: block;
  float: inline-end;
  inline-size: 45%;
  block-size: 7px;
  overflow: hidden;
  border-radius: 4px;
  margin-block: 7px 0;
  background: var(--color-field);
}

.share span {
  display: block;
  height: 100%;
  border-radius: 4px;
  background: var(--color-accent);
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) [data-source-statistics] {
    position: relative;
    min-block-size: 590px;
    border-radius: var(--radius-panel);
    border-color: var(--glass-border);
    background: var(--glass-fill);
  }

  :global(:root[data-ambient-desktop]) [data-source-statistics] > summary {
    min-block-size: 74px;
    padding: 20px 24px;
    background: transparent;

    @include type.text-style(section);
    @include type.text-weight(extra-bold);
  }

  :global(:root[data-ambient-desktop]) [data-source-statistics] > div {
    padding: 16px 24px;
  }

  :global(:root[data-ambient-desktop]) .body section {
    padding-block: 8px;
  }

  :global(:root[data-ambient-desktop]) .operations dl {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 6rem), 1fr));
    gap: 12px;
  }

  :global(:root[data-ambient-desktop]) .operations dd {
    @include type.text-style(section);
    @include type.text-weight(extra-bold);
  }

  :global(:root[data-ambient-desktop]) .inventory {
    display: contents;
  }

  :global(:root[data-ambient-desktop]) [data-statistics-expanded='true'][open] > summary svg {
    visibility: hidden;
  }

  :global(:root[data-ambient-desktop]) [data-statistics-expanded='true'] .header {
    position: absolute;
    inset-block-start: 14px;
    inset-inline-end: 16px;
  }

  :global(:root[data-ambient-desktop]) .description-hidden,
  :global(:root[data-ambient-desktop]) [data-statistics-expanded='true'] [data-inventory-scope='local'] > h3 {
    position: absolute;
    inline-size: 1px;
    block-size: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }

  :global(:root[data-ambient-desktop]) .body [data-inventory-scope='local'] {
    order: 2;
    padding-block-start: 0;
  }

  :global(:root[data-ambient-desktop]) .body [data-operation-scope='local'] {
    order: 3;
  }

  :global(:root[data-ambient-desktop]) .body [data-inventory-scope='storage'] {
    order: 4;
  }

  :global(:root[data-ambient-desktop]) .body [data-operation-scope='storage'] {
    order: 5;
  }
}
</style>
