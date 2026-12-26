<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ImageUp, RotateCcw } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { applyLocale } from '../../../shared/i18n'
import { UiButton, UiPanel, UiSelect, UiSwitch } from '../../../shared/ui'

defineProps<{ customImage: string | null, nonDefault: boolean, busy: boolean, error: string }>()
const emit = defineEmits<{ upload: [file: File], reset: [] }>()
const play = defineModel<boolean>('play', { required: true })
const page = defineModel<boolean>('page', { required: true })
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const language = computed<AppLocale>({
  get: () => locale.value,
  set: (value) => { locale.value = value; applyLocale(value) },
})
const fileInput = ref<HTMLInputElement>()
const languages: { label: string, value: AppLocale }[] = [{ label: 'Русский', value: 'ru' }, { label: 'English', value: 'en' }]
function choose(event: Event) {
  const input = event.target as HTMLInputElement
  const file = input.files?.[0]
  if (file) emit('upload', file)
  input.value = ''
}
</script>

<template>
  <div :class="$style.settings">
    <UiPanel :class="$style.panel">
      <div :class="$style.selects">
        <div>
          <label for="mobile-language">{{ t('language') }}</label>
          <UiSelect id="mobile-language" v-model="language" :label="t('language')" :options="languages" />
        </div>
        <div>
          <span :class="$style.label">{{ t('theme') }}</span>
          <span :class="$style.theme">{{ t('dark') }}</span>
        </div>
      </div>
      <h2>{{ t('androidMobile.mainBackground') }}</h2>
      <div :class="$style.upload" :data-preview="!!customImage">
        <img v-if="customImage" :src="customImage" alt="" :class="$style.preview">
        <div :class="$style.actions">
          <input ref="fileInput" type="file" accept="image/jpeg,image/png,image/webp" hidden @change="choose">
          <UiButton variant="primary" :disabled="busy" @click="fileInput?.click()">
            <ImageUp :size="20" />
            {{ t('background.choose') }}
          </UiButton>
          <UiButton v-if="nonDefault" variant="soft" :disabled="busy" @click="emit('reset')">
            <RotateCcw :size="18" />
            {{ t('background.reset') }}
          </UiButton>
        </div>
      </div>
      <p :class="$style.hint">
        {{ t('background.formats') }}
      </p>
      <p v-if="busy" role="status" :class="$style.hint">
        {{ t('background.saving') }}
      </p>
      <p v-if="error" role="alert" :class="$style.error">
        {{ t(error) }}
      </p>
      <div :class="$style.toggle">
        <div>
          <strong>{{ t('background.track') }}</strong>
          <p>{{ t('background.trackHint') }}</p>
        </div>
        <UiSwitch id="mobile-track-backdrop" v-model="play" :disabled="busy" :label="t('background.track')" />
      </div>
      <div :class="$style.toggle">
        <div>
          <strong>{{ t('background.collection') }}</strong>
          <p>{{ t('background.collectionHint') }}</p>
        </div>
        <UiSwitch id="mobile-collection-backdrop" v-model="page" :disabled="busy" :label="t('background.collection')" />
      </div>
    </UiPanel>
    <slot />
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.settings {
  display: grid;
  gap: 12px;
}

.panel {
  display: grid;
  gap: 12px;
  padding: 18px;
}

.panel h2 {
  margin: 0;

  @include type.text-style(lead);
  @include type.text-weight(bold);
}

.selects {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
}

.selects label, .label {
  display: block;
  margin-block-end: 6px;
  color: var(--color-text-secondary);

  @include type.text-style(body);
}

.theme {
  display: flex;
  align-items: center;
  min-block-size: var(--control-size);
  padding-inline: 16px;
  border: 1px solid var(--glass-border);
  border-radius: var(--radius-control);
  background: var(--ag-control-fill);

  @include type.text-weight(bold);
}

.upload {
  display: grid;
  gap: 8px;
}

.upload[data-preview='true'] {
  grid-template-columns: 84px minmax(0, 1fr);
}

.preview {
  inline-size: 84px;
  block-size: 84px;
  object-fit: cover;
  border: 1px solid var(--glass-border);
  border-radius: 14px;
}

.actions {
  min-inline-size: 0;
  display: grid;
  gap: 6px;
  align-content: start;
}

.actions button {
  justify-content: center;
  min-block-size: 42px;
  padding-inline: 8px;
  white-space: normal;
  text-wrap: balance;
}

.actions svg {
  flex: 0 0 auto;
}

.hint, .toggle p, .error {
  margin: 0;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.error {
  color: var(--color-error);
}

.toggle {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: start;
  gap: 12px;
}

.toggle {
  border-block-start: 1px solid var(--glass-border);
  padding-block-start: 10px;
}

.toggle + .toggle {
  border-block-start: 0;
  padding-block-start: 0;
}

.toggle strong {
  display: block;
  margin-block-end: 3px;

  @include type.text-style(body);
  @include type.text-weight(bold);
}
</style>
