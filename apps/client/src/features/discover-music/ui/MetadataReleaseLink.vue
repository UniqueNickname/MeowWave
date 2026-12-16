<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField } from '../../../shared/ui'

defineProps<{ disabled: boolean }>()
const emit = defineEmits<{ open: [id: string] }>()
const RELEASE_PATH = /^\/release\/([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\/?$/i
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const link = ref('')
const invalid = ref(false)

function open() {
  invalid.value = false
  try {
    const url = new URL(link.value.trim())
    const match = RELEASE_PATH.exec(url.pathname)
    if (url.protocol !== 'https:' || url.hostname !== 'musicbrainz.org' || url.username || url.password || url.port || !match?.[1])
      throw new Error('Invalid release URL')
    emit('open', match[1])
  } catch {
    invalid.value = true
  }
}
</script>

<template>
  <details :class="$style.direct">
    <summary>{{ t('metadataOpenOfficialRelease') }}</summary>
    <form :class="$style.form" @submit.prevent="open">
      <UiField id="metadata-release-link" v-model="link" :label="t('metadataReleaseLink')" :disabled="disabled" placeholder="https://musicbrainz.org/release/…" />
      <UiButton type="submit" :disabled="disabled || !link.trim()">
        {{ t('metadataOpenOfficialRelease') }}
      </UiButton>
    </form>
    <p v-if="invalid" role="alert">
      {{ t('metadataInvalidReleaseLink') }}
    </p>
  </details>
</template>

<style module lang="scss">
.direct summary {
  cursor: pointer;
}

.form {
  display: grid;
  gap: var(--space-xs);
  margin-block-start: var(--space-sm);
}
</style>
