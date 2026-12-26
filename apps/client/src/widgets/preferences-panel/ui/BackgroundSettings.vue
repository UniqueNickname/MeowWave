<script setup lang="ts">
import type { BackgroundSettings } from '../../../shared/background'
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ImagePlus, RotateCcw } from '@lucide/vue'
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useBackgroundPreferences } from '../../../shared/background'
import defaultBackground from '../../../shared/background/assets/ambient-aurora.png'
import { isNativeApp } from '../../../shared/platform'
import { UiButton, UiPanel, UiSwitch } from '../../../shared/ui'

defineProps<{ nonDefaultBackground: boolean }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const input = ref<HTMLInputElement>()
const error = ref('')
const nativeApp = isNativeApp()
const background = useBackgroundPreferences()
const { settings, customImage, busy } = background
onMounted(() => { void background.load() })

async function upload(event: Event) {
  const target = event.target as HTMLInputElement
  const file = target.files?.[0]
  target.value = ''
  if (!file) return
  error.value = ''
  try {
    await background.upload(file)
  } catch (reason) {
    error.value = String(reason).includes('BACKGROUND_INVALID_IMAGE') ? 'invalid' : 'saveError'
  }
}

async function reset() {
  error.value = ''
  try {
    await background.reset()
  } catch {
    error.value = 'saveError'
  }
}

function update(name: keyof BackgroundSettings, value: boolean) {
  error.value = background.updateSetting(name, value) ? '' : 'saveError'
}
</script>

<template>
  <UiPanel aria-labelledby="background-heading">
    <h2 id="background-heading" :class="$style.heading">
      {{ t('background.title') }}
    </h2>
    <div :class="$style['image-row']">
      <img :src="customImage || defaultBackground" alt="" :class="$style.preview">
      <div :class="$style['image-actions']">
        <input ref="input" type="file" accept="image/png,image/jpeg,image/webp" hidden @change="upload">
        <UiButton :disabled="!nativeApp || busy" @click="input?.click()">
          <ImagePlus :size="18" aria-hidden="true" />{{ t('background.choose') }}
        </UiButton>
        <UiButton v-if="nonDefaultBackground" variant="soft" :disabled="busy" @click="reset">
          <RotateCcw :size="16" aria-hidden="true" />{{ t('background.reset') }}
        </UiButton>
        <p :class="$style.description" role="status">
          {{ busy ? t('background.saving') : t('background.formats') }}
        </p>
      </div>
    </div>
    <p :class="$style.description">
      {{ t('background.description') }}
    </p>
    <div :class="$style.setting">
      <div>
        <label for="background-track">{{ t('background.track') }}</label>
        <p :class="$style.description">
          {{ t('background.trackHint') }}
        </p>
      </div>
      <UiSwitch id="background-track" :label="t('background.track')" :model-value="settings.onTrack" :disabled="busy" @update:model-value="update('onTrack', $event)" />
    </div>
    <div :class="$style.setting">
      <div>
        <label for="background-collection">{{ t('background.collection') }}</label>
        <p :class="$style.description">
          {{ t('background.collectionHint') }}
        </p>
      </div>
      <UiSwitch id="background-collection" :label="t('background.collection')" :model-value="settings.onCollection" :disabled="busy" @update:model-value="update('onCollection', $event)" />
    </div>
    <p v-if="error" :class="$style.error" role="alert">
      {{ error === 'invalid' ? t('background.invalid') : t('background.saveError') }}
    </p>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.heading {
  margin: 0 0 var(--space-sm);

  @include type.text-style(section);
}

.description {
  margin: var(--space-xs) 0;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.image-row, .image-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}

.image-row {
  margin-block: var(--space-md);
}

.image-actions {
  flex: 1;
  min-inline-size: min(100%, 12rem);
}

.image-actions > p {
  flex-basis: 100%;
}

.preview {
  inline-size: min(100%, 10rem);
  aspect-ratio: 16 / 9;
  object-fit: cover;
  border-radius: var(--radius-control);
}

.setting {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-md);
  margin-block-start: var(--space-sm);
}

.error {
  color: var(--color-error);
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .heading {
    @include type.text-style(lead);
  }

  :global(:root[data-ambient-desktop]) .image-row {
    align-items: flex-start;
    gap: 14px;
    margin-block: 12px;
  }

  :global(:root[data-ambient-desktop]) .preview {
    inline-size: 88px;
    block-size: 88px;
    aspect-ratio: 1;
    border: 1px solid var(--glass-border);
    border-radius: 16px;
  }

  :global(:root[data-ambient-desktop]) .image-actions {
    align-items: center;
    justify-content: flex-start;
  }

  :global(:root[data-ambient-desktop]) .image-actions > button:first-of-type {
    background: var(--fill-accent);
    color: var(--color-on-accent);
    border-color: transparent;
  }

  :global(:root[data-ambient-desktop]) .image-actions > p {
    flex: 1 1 8rem;
  }

  :global(:root[data-ambient-desktop]) .setting {
    padding-block: 18px;
    border-block-start: 1px solid var(--glass-border);
    margin: 0;
  }

  :global(:root[data-ambient-desktop]) .setting label {
    @include type.text-style(body);
    @include type.text-weight(bold);
  }
}
</style>
