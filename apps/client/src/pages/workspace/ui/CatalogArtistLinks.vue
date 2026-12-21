<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ExactArtistLinkPreview } from '../../../shared/platform'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { confirmExactArtistLink, previewExactArtistLink } from '../../../shared/platform'
import { UiButton, UiDisclosure, UiField, UiSelect } from '../../../shared/ui'

const props = defineProps<{ id: string; existing: string[]; disabled: boolean }>()
const emit = defineEmits<{ linked: [] }>()
const exactId = /^[1-9]\d{0,19}$/
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const sources = [
  { value: 'ne-b-', label: 'NetEase Cloud Music' },
  { value: '', label: 'Deezer' },
  { value: 'mc-b-', label: 'Monochrome' },
  { value: 'bc-b-', label: 'Bandcamp' },
]
const identify = (id: string) => sources.find(source => source.value && id.startsWith(source.value)) ?? sources[1]!
const label = (id: string) => `${identify(id).label}: ${id.slice(identify(id).value.length)}`
const options = computed(() => sources.filter(source => !props.existing.some(id => identify(id) === source)))
const source = ref('ne-b-')
const raw = ref('')
const preview = ref<ExactArtistLinkPreview>()
const busy = ref(false)
const issue = ref<'notFound' | 'conflict' | 'unavailable' | 'forbidden'>()
const valid = computed(() => exactId.test(raw.value.trim()) && options.value.some(option => option.value === source.value))
let generation = 0
let key = ''
onScopeDispose(() => { generation++ })

watch(options, choices => {
  if (!choices.some(item => item.value === source.value)) source.value = choices[0]?.value ?? 'ne-b-'
}, { immediate: true })

function clear() {
  generation++
  preview.value = undefined
  issue.value = undefined
  busy.value = false
}

watch([source, raw], clear, { flush: 'sync' })

function failure(reason: unknown) {
  const code = typeof reason === 'string' ? reason
    : (reason && typeof reason === 'object' && 'code' in reason ? reason.code : '')
  issue.value = code === 'SYNC_CONFLICT' ? 'conflict'
    : code === 'ARTIST_NOT_FOUND' ? 'notFound'
      : code === 'AUTH_FORBIDDEN' ? 'forbidden' : 'unavailable'
}

async function check() {
  if (!valid.value || props.disabled || busy.value) return
  clear()
  const stamp = generation
  const expected = source.value + raw.value.trim()
  busy.value = true
  try {
    const result = await previewExactArtistLink(props.id, expected)
    if (stamp !== generation) return
    if (result.candidate_id !== expected || !result.discovery_ids?.length || !result.candidate_name) throw new Error('Invalid provider response')
    key = crypto.randomUUID()
    preview.value = result
  } catch (reason) {
    if (stamp === generation) failure(reason)
  } finally {
    if (stamp === generation) busy.value = false
  }
}

async function confirm() {
  if (!preview.value || props.disabled || busy.value) return
  const stamp = generation
  const candidate = preview.value
  busy.value = true
  issue.value = undefined
  try {
    const result = await confirmExactArtistLink(props.id, candidate, key)
    if (stamp !== generation) return
    if (result.candidate_id !== candidate.candidate_id) throw new Error('Invalid confirmation')
    emit('linked')
    raw.value = ''
  } catch (reason) {
    if (stamp === generation) failure(reason)
  } finally {
    if (stamp === generation) busy.value = false
  }
}
</script>

<template>
  <UiDisclosure compact :label="t('artistLinks.title')">
    <div :class="$style.content">
      <ul :class="$style.list">
        <li v-for="profileId in existing" :key="profileId">
          <code>{{ label(profileId) }}</code>
        </li>
      </ul>
      <template v-if="options.length">
        <p :class="$style.help">
          {{ t('artistLinks.help') }}
        </p>
        <UiSelect id="artist-link-source" v-model="source" :label="t('artistLinks.source')" :options="options" :disabled="disabled || busy" />
        <UiField id="artist-link-id" v-model="raw" :label="t('artistLinks.id')" :max-length="20" autocomplete="off" :disabled="disabled || busy" />
        <div v-if="preview" :class="$style.content" role="status">
          <span><strong>{{ preview.candidate_name }}</strong> · <code>{{ label(preview.candidate_id) }}</code></span>
          <p :class="$style.help">
            {{ t('artistLinks.confirmHelp') }}
          </p>
          <div :class="$style.actions">
            <UiButton type="button" variant="ghost" :disabled="busy" @click="clear">
              {{ t('artistEditor.cancel') }}
            </UiButton>
            <UiButton type="button" variant="primary" :disabled="disabled || busy" @click="confirm">
              {{ t('artistLinks.confirm') }}
            </UiButton>
          </div>
        </div>
        <div v-else>
          <UiButton type="button" variant="ghost" :disabled="disabled || busy || !valid" @click="check">
            {{ t('artistLinks.preview') }}
          </UiButton>
        </div>
      </template>
      <p v-if="busy" role="status" :class="$style.help">
        {{ t('artistLinks.working') }}
      </p>
      <p v-if="issue" role="alert" :class="$style.error">
        {{ t(`artistLinks.${issue}`) }}
      </p>
    </div>
  </UiDisclosure>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.content, .list {
  display: grid;
  gap: var(--space-xs);
  overflow-wrap: anywhere;
}

.list {
  margin: 0;
  padding-inline-start: var(--space-md);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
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
</style>
