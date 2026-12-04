<script setup lang="ts">
import { Settings } from '@lucide/vue'
import { ref, watchSyncEffect } from 'vue'
import { useI18n } from 'vue-i18n'
import { useAccountSession } from '../features/account-session'
import { AccessPage } from '../pages/access'
import { WorkspacePage } from '../pages/workspace'
import { applyLocale, type AppLocale, type Messages } from '../shared/i18n'
import { isNativeApp } from '../shared/platform'
import { applyTheme, getInitialTheme, type Theme } from '../shared/theme'
import { UiButton } from '../shared/ui'
import { PreferencesDialog, PreferencesPanel } from '../widgets/preferences-panel'

const { locale, t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const theme = ref<Theme>(getInitialTheme())
const settings = ref<InstanceType<typeof PreferencesDialog>>()
const nativeApp = isNativeApp()
const session = useAccountSession()
const { account } = session

watchSyncEffect(() => applyLocale(locale.value))
watchSyncEffect(() => applyTheme(theme.value))
</script>

<template>
  <main v-if="!nativeApp" class="preview">
    <h1>MeowWave</h1>
    <PreferencesPanel v-model="theme" />
  </main>
  <template v-else>
    <WorkspacePage v-if="account" :account="account" :session="session" @settings="settings?.open()" />
    <template v-else>
      <UiButton class="access-settings" variant="ghost" :aria-label="t('settings')" @click="settings?.open()">
        <Settings :size="21" aria-hidden="true" />
      </UiButton>
      <AccessPage :session="session" />
    </template>
    <PreferencesDialog ref="settings" v-model="theme" />
  </template>
</template>

<style scoped>
.preview { max-inline-size: 42rem; margin: auto; padding: var(--space-lg); }
.access-settings { position: absolute; inset-block-start: var(--space-sm); inset-inline-end: var(--space-sm); }
</style>
