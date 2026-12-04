<script setup lang="ts">
import { House, LibraryBig, LogOut, Music2, Settings } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import type { AccountSession } from '../../../features/account-session'
import { AccountDevices } from '../../../features/manage-devices'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Account } from '../../../shared/platform'
import { BrandMark, UiButton, UiPanel } from '../../../shared/ui'

const { account, session } = defineProps<{ account: Account, session: AccountSession }>()
defineEmits<{ settings: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { busy, errorKey } = session
</script>

<template>
  <div class="workspace">
    <header class="topbar">
      <div class="wordmark"><BrandMark /> MeowWave</div>
      <UiButton variant="ghost" @click="$emit('settings')">
        <Settings :size="19" aria-hidden="true" /> {{ t('settings') }}
      </UiButton>
    </header>
    <aside class="library">
      <h2><LibraryBig :size="19" aria-hidden="true" /> {{ t('library') }}</h2>
      <div class="current"><House :size="18" aria-hidden="true" /> {{ t('home') }}</div>
    </aside>
    <main class="main">
      <header class="workspace-heading"><h1>{{ t('home') }}</h1></header>
      <div class="empty">
        <div class="empty-icon"><Music2 :size="34" aria-hidden="true" /></div>
        <h2>{{ t('libraryUnavailable') }}</h2>
      </div>
    </main>
    <UiPanel class="profile" aria-labelledby="profile-heading">
      <h2 id="profile-heading">{{ t('authAccount') }}</h2>
      <p id="auth-account">{{ account.username }}</p>
      <p v-if="account.status === 'must_change_password'" class="muted">{{ t('authPasswordRequired') }}</p>
      <AccountDevices v-if="account.status === 'active'" @expired="session.loadProfile" />
      <p v-if="errorKey" role="alert" class="error">{{ t(errorKey) }}</p>
      <UiButton id="auth-signout" :disabled="busy" @click="session.logout">
        <LogOut :size="18" aria-hidden="true" /> {{ t('authSignOut') }}
      </UiButton>
    </UiPanel>
  </div>
</template>

<style scoped>
.workspace {
  display: grid;
  grid-template-columns: minmax(9rem, 0.7fr) minmax(0, 3fr) minmax(12rem, 0.95fr);
  grid-template-rows: auto minmax(28rem, 1fr);
  min-block-size: 100vh;
  min-block-size: 100dvh;
  gap: var(--space-sm);
  padding: var(--space-sm);
}
.topbar { grid-column: 1 / -1; display: flex; justify-content: space-between; align-items: center; padding-inline: var(--space-md); }
.wordmark, .library h2, .current { display: flex; align-items: center; gap: var(--space-sm); }
.wordmark { font-weight: 730; font-size: 1.14rem; }
.wordmark > :first-child { font-size: 1.8rem; }
.library, .main {
  overflow: auto;
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
  min-inline-size: 0;
  padding: var(--space-md);
}
.main {
  display: flex;
  flex-direction: column;
  padding: 0;
  background: var(--color-elevated);
}
.workspace-heading {
  padding: clamp(1rem, 3vw, 2rem);
  background: var(--fill-workspace-header) var(--color-surface);
  border-block-end: 1px solid var(--color-panel-border);
}
.library h2, .profile h2 { font-size: 1rem; margin-block: 0 var(--space-md); }
.current { min-block-size: var(--control-size); border-radius: var(--radius-control); background: var(--color-selected); color: var(--color-accent); padding-inline: var(--space-sm); }
h1 { margin: 0; font-size: clamp(1.7rem, 4vw, 2.45rem); letter-spacing: -0.035em; }
.empty { display: grid; flex: 1; align-content: center; justify-items: center; text-align: center; padding: var(--space-lg); }
.empty h2 { color: var(--color-text-secondary); font-size: 1.1rem; }
.empty-icon { display: grid; place-items: center; inline-size: 4.5rem; block-size: 4.5rem; border-radius: var(--radius-panel); background: var(--color-elevated); color: var(--color-accent); }
.profile { align-self: stretch; }
#auth-account { overflow-wrap: anywhere; font-weight: 700; }
.muted { color: var(--color-text-secondary); }
.error { color: var(--color-error); }
@media (max-width: 46rem) {
  .workspace { grid-template-columns: minmax(0, 1fr); grid-template-rows: auto minmax(18rem, 1fr) auto; }
  .library { display: none; }
}
</style>
