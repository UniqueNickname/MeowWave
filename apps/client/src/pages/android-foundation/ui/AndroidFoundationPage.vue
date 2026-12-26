<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { CircleCheck, LogOut, QrCode } from '@lucide/vue'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import defaultBackground from '../../../shared/background/assets/ambient-aurora.png'
import { androidAccount } from '../../../shared/platform'
import { BrandMark, UiAmbientBackground, UiButton, UiField, UiPanel } from '../../../shared/ui'
import { accountError, useAndroidAccount } from '../model/useAndroidAccount'
import AndroidAccountSettings from './AndroidAccountSettings.vue'
import AndroidMobileShell from './AndroidMobileShell.vue'
import AndroidSyncConflicts from './AndroidSyncConflicts.vue'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { runtime, account, busy, error, syncStatus, syncError, checkRuntime, run, requestSync } = useAndroidAccount()
const serverUrl = ref('')
const username = ref('')
const password = ref('')
const newPassword = ref('')
const repeatPassword = ref('')

async function signIn() {
  try {
    await run(() => androidAccount.login(serverUrl.value.trim(), username.value.trim(), password.value))
  } finally {
    password.value = ''
  }
}

async function changePassword() {
  if (newPassword.value !== repeatPassword.value) {
    error.value = 'authPasswordMismatch'
    return
  }
  try {
    await run(() => androidAccount.changePassword(password.value, newPassword.value))
  } finally {
    password.value = ''
    newPassword.value = ''
    repeatPassword.value = ''
  }
}
</script>

<template>
  <AndroidMobileShell
    v-if="account?.state === 'signed_in' && !account.must_change_password"
    :key="account.server_id + account.account_id" :username="account.username"
    :recordings="syncStatus?.recordings ?? 0" :likes="syncStatus?.likes ?? 0"
    :playlist-count="syncStatus?.playlists ?? 0" :profile-identity="account.server_id + account.account_id" :offline="account.offline || syncStatus?.state === 'offline' || syncStatus?.state === 'offline_empty'" @sync="requestSync"
  >
    <template #settings>
      <div :class="$style['account-page']">
        <UiPanel :class="$style['account-card']" :aria-busy="busy">
          <div :class="$style.identity">
            <span :class="$style['account-avatar']" aria-hidden="true">{{ account.username.slice(0, 1).toUpperCase() }}</span>
            <div>
              <h2>{{ account.username }}</h2>
              <p role="status">
                {{ t(account.offline ? 'androidAccount.offline' : 'androidAccount.connected') }}
              </p>
            </div>
          </div>
          <div :class="$style['connection-row']">
            <p>{{ account.server_url }}</p>
            <UiButton variant="ghost" :disabled="busy" @click="run(androidAccount.status)">
              {{ t('androidAccount.checkConnection') }}
            </UiButton>
          </div>
          <p v-if="account.notice" :class="$style.error">
            {{ t(accountError(account.notice)) }}
          </p>
          <p v-if="error" role="alert" :class="$style.error">
            {{ t(error) }}
          </p>
        </UiPanel>
        <AndroidAccountSettings :server-url="account.server_url" :device-id="account.device_id" :busy="busy" :change-server="(url, secret) => run(() => androidAccount.changeServer(url, secret))" />
        <UiPanel :class="$style['account-card']">
          <h2>{{ t('androidPersonal.syncHeading') }}</h2>
          <p v-if="syncError" role="alert">
            {{ t(syncError) }}
          </p>
          <p v-else-if="!syncStatus || syncStatus.state === 'syncing'" role="status">
            {{ t('syncSnapshotLoading') }} {{ syncStatus?.staged || '' }}
          </p>
          <p v-else role="status" :class="{ [$style['sync-ready']]: syncStatus.state === 'ready' }">
            <CircleCheck v-if="syncStatus.state === 'ready'" :size="21" aria-hidden="true" />
            <span>{{ t(syncStatus.state === 'offline' ? 'androidAccount.syncOffline' : syncStatus.state === 'offline_empty' ? 'androidAccount.syncOfflineEmpty' : 'syncSnapshotUpdated') }}</span>
          </p>
          <dl v-if="syncStatus" :class="$style.counts">
            <dt>{{ t('androidAccount.catalogCount') }}</dt><dd>{{ syncStatus.recordings }}</dd>
            <dt>{{ t('androidAccount.playlistCount') }}</dt><dd>{{ syncStatus.playlists }}</dd>
            <dt>{{ t('androidAccount.likeCount') }}</dt><dd>{{ syncStatus.likes }}</dd>
            <dt v-if="syncStatus.pending">
              {{ t('androidAccount.pendingCount') }}
            </dt>
            <dd v-if="syncStatus.pending">
              {{ syncStatus.pending }}
            </dd>
          </dl>
          <UiButton v-if="syncError" @click="requestSync">
            {{ t('authRetry') }}
          </UiButton>
        </UiPanel>
        <AndroidSyncConflicts v-if="syncStatus?.conflicts" :refresh="requestSync" />
        <UiButton :class="$style.signout" variant="ghost" :disabled="busy" @click="run(androidAccount.logout)">
          <LogOut :size="20" aria-hidden="true" />{{ t('authSignOut') }}
        </UiButton>
      </div>
    </template>
  </AndroidMobileShell>
  <div v-else :class="$style.screen">
    <UiAmbientBackground :candidates="[defaultBackground]" :default-image="defaultBackground" />
    <main :class="$style.content">
      <header :class="$style.brand">
        <BrandMark />
        <h1>MeowWave</h1>
      </header>
      <UiPanel :class="$style.panel" :aria-busy="busy">
        <template v-if="runtime === null">
          <h2>{{ t('androidFoundation.title') }}</h2>
          <p role="alert">
            {{ t('androidFoundation.unavailable') }}
          </p>
          <UiButton @click="checkRuntime">
            {{ t('authRetry') }}
          </UiButton>
        </template>
        <template v-else-if="!account">
          <h2>{{ t('authAccount') }}</h2>
          <p v-if="busy" role="status">
            {{ t('runtimeLoading') }}
          </p>
          <p v-if="error" role="alert" :class="$style.error">
            {{ t(error) }}
          </p>
          <UiButton v-if="error" :disabled="busy" @click="checkRuntime">
            {{ t('authRetry') }}
          </UiButton>
          <UiButton v-if="error && runtime" variant="ghost" :disabled="busy" @click="run(androidAccount.logout)">
            {{ t('authSignOut') }}
          </UiButton>
        </template>
        <template v-else-if="account?.state === 'signed_out'">
          <h2>{{ t('authConnectHeading') }}</h2>
          <p>{{ t('androidAccount.scanHint') }}</p>
          <UiButton variant="primary" :disabled="busy" @click="run(() => androidAccount.scan(t('androidAccount.scanPrompt')))">
            <QrCode aria-hidden="true" :size="20" />
            {{ t('androidAccount.scan') }}
          </UiButton>
          <div :class="$style.divider">
            <span>{{ t('androidAccount.manual') }}</span>
          </div>
          <form :class="$style.form" @submit.prevent="signIn">
            <UiField id="android-server" v-model="serverUrl" :label="t('authServer')" type="url" placeholder="https://music.example.com" :disabled="busy" :max-length="512" required />
            <UiField id="android-username" v-model="username" :label="t('authUsername')" autocomplete="username" :disabled="busy" :max-length="128" required />
            <UiField id="android-password" v-model="password" :label="t('authPassword')" type="password" autocomplete="current-password" :disabled="busy" :max-length="128" :reveal-label="t('authShowPassword')" :conceal-label="t('authHidePassword')" required />
            <UiButton type="submit" :disabled="busy">
              {{ busy ? t('authChecking') : t('authSignIn') }}
            </UiButton>
          </form>
          <p v-if="error" role="alert" :class="$style.error">
            {{ t(error) }}
          </p>
        </template>
        <template v-else-if="account?.state === 'pairing'">
          <h2>{{ t('androidAccount.connectDevice') }}</h2>
          <dl>
            <dt>{{ t('authServer') }}</dt>
            <dd>{{ account.server_url }}</dd>
            <dt>{{ t('androidAccount.device') }}</dt>
            <dd>{{ account.device_name }}</dd>
          </dl>
          <template v-if="account.code">
            <p>{{ t('androidAccount.compare') }}</p>
            <output :class="$style.code">{{ account.code }}</output>
            <p role="status">
              {{ t('androidAccount.waiting') }}
            </p>
            <UiButton v-if="error" :disabled="busy" @click="run(androidAccount.poll)">
              {{ t('authRetry') }}
            </UiButton>
          </template>
          <template v-else>
            <p>{{ t('androidAccount.verifyServer') }}</p>
            <UiButton variant="primary" :disabled="busy" @click="run(androidAccount.claim)">
              {{ busy ? t('authChecking') : t('androidAccount.connect') }}
            </UiButton>
          </template>
          <p v-if="error" role="alert" :class="$style.error">
            {{ t(error) }}
          </p>
          <UiButton variant="ghost" :disabled="busy" @click="run(androidAccount.cancel)">
            {{ t('devicePairCancel') }}
          </UiButton>
        </template>
        <template v-else-if="account?.state === 'signed_in'">
          <h2>{{ account.username }}</h2>
          <p :class="$style.success" role="status">
            {{ t(account.offline ? 'androidAccount.offline' : 'androidAccount.connected') }}
          </p>
          <p :class="$style.address">
            {{ account.server_url }}
          </p>
          <template v-if="account.must_change_password">
            <p>{{ t('authPasswordRequired') }}</p>
            <form :class="$style.form" @submit.prevent="changePassword">
              <UiField id="android-old-password" v-model="password" type="password" :label="t('authCurrentPassword')" autocomplete="current-password" :disabled="busy" required />
              <UiField id="android-new-password" v-model="newPassword" type="password" :label="t('androidAccount.newPassword')" autocomplete="new-password" :disabled="busy" required />
              <UiField id="android-repeat-password" v-model="repeatPassword" type="password" :label="t('androidAccount.repeatPassword')" autocomplete="new-password" :disabled="busy" required />
              <UiButton variant="primary" type="submit" :disabled="busy">
                {{ t('androidAccount.changePassword') }}
              </UiButton>
            </form>
          </template>
          <p v-if="account.notice" :class="$style.error">
            {{ t(accountError(account.notice)) }}
          </p>
          <p v-if="error" role="alert" :class="$style.error">
            {{ t(error) }}
          </p>
          <UiButton :disabled="busy" @click="run(androidAccount.status)">
            {{ t('androidAccount.checkConnection') }}
          </UiButton>
          <UiButton variant="ghost" :disabled="busy" @click="run(androidAccount.logout)">
            {{ t('authSignOut') }}
          </UiButton>
        </template>
      </UiPanel>
      <footer v-if="runtime && account" :class="$style.runtime">
        <span>{{ t('androidFoundation.ready') }}</span>
        <span>{{ t('androidAccount.secureReady') }} · {{ runtime.architecture }}</span>
      </footer>
    </main>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.account-page {
  display: grid;
  gap: 14px;
}

.account-card {
  display: grid;
  gap: 12px;
  padding: 18px;
}

.account-card h2, .account-card p, .account-card dl, .account-card dd {
  margin: 0;
  overflow-wrap: anywhere;
}

.account-card h2 {
  @include type.text-style(lead);
  @include type.text-weight(bold);
}

.account-card p, .counts dt {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.identity {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  align-items: center;
  gap: 16px;
  min-inline-size: 0;
}

.identity h2 {
  @include type.text-style(section);
}

.account-avatar {
  display: grid;
  place-items: center;
  inline-size: 52px;
  block-size: 52px;
  border-radius: 50%;
  color: var(--color-on-accent);
  background: var(--ag-mobile-avatar-fill);

  @include type.text-style(title);
  @include type.text-weight(bold);
}

.connection-row {
  display: grid;
  gap: 4px;
  border-block-start: 1px solid var(--glass-border);
  padding-block-start: 8px;
}

.connection-row button {
  justify-self: start;
  padding-inline-start: 0;
}

.account-card .sync-ready {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--color-positive);

  @include type.text-style(body);
  @include type.text-weight(bold);
}

.sync-ready svg {
  flex: 0 0 auto;
}

.counts {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  gap: 6px 12px;
}

.signout {
  justify-self: center;
  color: var(--color-negative);
  min-block-size: 48px;
}

.screen {
  position: relative;
  isolation: isolate;
  min-block-size: 100vh;
  display: grid;
  place-items: center;
  padding: var(--space-lg);

  @supports (height: 100dvh) {
    min-block-size: 100dvh;
  }

  @include type.text-legacy-webview-fallback;
}

.content {
  z-index: 1;
  inline-size: 100%;
  max-inline-size: 28rem;
}

.brand {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-sm);
  margin-block-end: var(--space-xl);

  @include type.text-style(title);
}

.brand h1 {
  margin: 0;

  @include type.text-style(title);
}

.panel, .form {
  display: grid;
  gap: var(--space-md);
}

.panel h2, .panel p, .panel dl, .panel dd {
  margin: 0;
  overflow-wrap: anywhere;
}

.panel h2 {
  @include type.text-heading(section);
}

.panel p, .panel dt {
  color: var(--color-text-secondary);
}

.panel dl {
  display: grid;
  gap: var(--space-xs);
}

.panel dd {
  margin-block-end: var(--space-sm);
}

.panel button, .panel input {
  min-block-size: 48px;
}

.panel .success {
  color: var(--color-positive);
}

.panel .error, .account-card .error {
  color: var(--color-negative);
}

.divider {
  display: flex;
  align-items: center;
  gap: var(--space-md);
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.divider::before, .divider::after {
  flex: 1;
  block-size: var(--border-width);
  background: var(--color-border);
  content: '';
}

.code {
  padding: var(--space-lg);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-accent);

  @include type.text-align-center;
  @include type.text-device-code-spacing;
  @include type.text-tabular;
  @include type.text-style(title);
}

.runtime {
  display: grid;
  gap: var(--space-xs);
  margin-block-start: var(--space-md);
  color: var(--color-text-secondary);

  @include type.text-align-center;
  @include type.text-style(secondary);
}
</style>
