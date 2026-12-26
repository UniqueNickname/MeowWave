<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDownloadControl, AndroidDownloadSnapshot } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure, UiField, UiSwitch } from '../../../shared/ui'

const props = defineProps<{
  snapshot?: AndroidDownloadSnapshot
  error: string
  busy: boolean
  command: (action: AndroidDownloadControl) => Promise<void>
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const autoLiked = ref(false)
const wifiOnly = ref(true)
const autoCleanup = ref(true)
const quota = ref('5')
const dirty = ref(false)
function restore() {
  if (!props.snapshot) return
  const settings = props.snapshot.settings
  autoLiked.value = settings.auto_liked
  wifiOnly.value = settings.wifi_only
  autoCleanup.value = settings.auto_cleanup
  quota.value = String(settings.quota_bytes / 1024 ** 3)
  dirty.value = false
}
watch(() => props.snapshot?.settings, () => { if (!dirty.value) restore() }, { immediate: true })
async function save() {
  const value = Number(quota.value)
  if (!Number.isFinite(value) || value < 0.25 || value > 200) return
  await props.command({ action: 'configure', auto_liked: autoLiked.value, wifi_only: wifiOnly.value, auto_cleanup: autoCleanup.value, quota_bytes: Math.round(value * 1024 ** 3) })
  if (!props.error) dirty.value = false
}
</script>

<template>
  <UiDisclosure :class="$style.policy" :label="t('androidDownloads.settings')">
    <div :class="$style.setting">
      <span>{{ t('androidDownloads.autoLiked') }}</span>
      <UiSwitch id="download-auto-liked" v-model="autoLiked" :disabled="busy || !snapshot" :label="t('androidDownloads.autoLiked')" @update:model-value="dirty = true" />
    </div>
    <div :class="$style.setting">
      <span>{{ t('androidDownloads.wifiOnly') }}</span>
      <UiSwitch id="download-wifi-only" v-model="wifiOnly" :disabled="busy || !snapshot" :label="t('androidDownloads.wifiOnly')" @update:model-value="dirty = true" />
    </div>
    <div :class="$style.setting">
      <span>{{ t('androidDownloads.autoCleanup') }}</span>
      <UiSwitch id="download-auto-cleanup" v-model="autoCleanup" :disabled="busy || !snapshot" :label="t('androidDownloads.autoCleanup')" @update:model-value="dirty = true" />
    </div>
    <UiField id="download-quota" v-model="quota" :label="t('androidDownloads.quota')" :disabled="busy || !snapshot" @update:model-value="dirty = true" />
    <UiButton :disabled="!dirty || busy || !(Number(quota) >= 0.25 && Number(quota) <= 200)" @click="save">
      {{ t('autoDownloadSave') }}
    </UiButton>
    <slot />
  </UiDisclosure>
</template>

<style module lang="scss">
.policy {
  border-radius: var(--radius-control);
  background: var(--workspace-surface, var(--color-surface));
  background-image: var(--fill-panel);
}

.policy :global(summary) {
  min-block-size: 48px;
}

.setting {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: var(--space-sm);
  min-block-size: 48px;
}

.setting span {
  overflow-wrap: anywhere;
}

.setting button {
  position: relative;
  min-inline-size: 48px;
}

.setting button::before {
  position: absolute;
  inset: -10px 0;
  content: '';
}
</style>
