<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import type { AppLocale, Messages } from '../shared/i18n'
import { connectAccount, logoutAccount, readAccount, type Account } from '../shared/platform'
import { readPreference, writePreference } from '../shared/preferences'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const lastServer = 'meowwave.server-url'
const account = ref<Account | null>(null)
const serverUrl = ref(readPreference(lastServer) ?? 'http://127.0.0.1:8787')
const username = ref('')
const password = ref('')
const invite = ref('')
const registering = ref(false)
const busy = ref(true)
const checkingProfile = ref(true)
const profileFailed = ref(false)
const errorKey = ref<keyof Messages>()

const errors: Record<string, keyof Messages> = {
  INVALID_SERVER_URL: 'authInvalidUrl',
  VALIDATION_FAILED: 'authValidation',
  AUTH_SESSION_EXPIRED: 'authExpired',
  AUTH_FORBIDDEN: 'authForbidden',
  AUTH_USERNAME_TAKEN: 'authUsernameTaken',
  AUTH_ALREADY_CONNECTED: 'authAlreadyConnected',
  RATE_LIMIT_EXCEEDED: 'authRateLimit',
  SERVICE_UNAVAILABLE: 'authServiceUnavailable',
  SERVER_UNREACHABLE: 'authUnreachable',
  DEVICE_UNAVAILABLE: 'authDeviceUnavailable',
  SAVED_SESSION_UNREADABLE: 'authSavedSessionUnreadable',
  CREDENTIAL_STORAGE_UNAVAILABLE: 'authCredentialStorageUnavailable',
}

function showError(error: unknown) {
  if (error === 'AUTH_INVALID_CREDENTIALS') {
    errorKey.value = registering.value ? 'authInvalidInvite' : 'authInvalidCredentials'
  } else {
    errorKey.value = typeof error === 'string' && Object.hasOwn(errors, error)
      ? errors[error]
      : 'authUnexpected'
  }
}

async function loadProfile() {
  busy.value = true
  checkingProfile.value = true
  profileFailed.value = false
  errorKey.value = undefined
  try {
    account.value = await readAccount()
  } catch (error) {
    profileFailed.value = error !== 'SAVED_SESSION_UNREADABLE'
    showError(error)
  } finally {
    busy.value = false
    checkingProfile.value = false
  }
}

async function connect() {
  if (busy.value) return
  busy.value = true
  errorKey.value = undefined
  try {
    account.value = await connectAccount({
      serverUrl: serverUrl.value,
      username: username.value,
      password: password.value,
      ...(registering.value ? { invite: invite.value.trim() } : {}),
    })
    writePreference(lastServer, serverUrl.value.trim())
    invite.value = ''
    registering.value = false
  } catch (error) {
    showError(error)
  } finally {
    password.value = ''
    busy.value = false
  }
}

async function logout() {
  if (busy.value) return
  busy.value = true
  errorKey.value = undefined
  try {
    await logoutAccount()
    account.value = null
  } catch (error) {
    showError(error)
  } finally {
    busy.value = false
  }
}

function toggleMode() {
  registering.value = !registering.value
  password.value = ''
  invite.value = ''
  errorKey.value = undefined
}

onMounted(loadProfile)
</script>

<template>
  <section :aria-busy="busy" aria-labelledby="account-heading">
    <h2 id="account-heading">{{ account ? t('authAccount') : t('authConnectHeading') }}</h2>
    <p v-if="errorKey" class="error" role="alert">{{ t(errorKey) }}</p>
    <div v-if="account" class="account">
      <div>
        <p id="auth-account">{{ account.username }}</p>
        <p v-if="account.status === 'must_change_password'" class="muted">{{ t('authPasswordRequired') }}</p>
      </div>
      <button id="auth-signout" type="button" :disabled="busy" @click="logout">{{ t('authSignOut') }}</button>
    </div>
    <button v-else-if="profileFailed" type="button" :disabled="busy" @click="loadProfile">{{ t('authRetry') }}</button>
    <p v-else-if="checkingProfile" role="status" class="muted">{{ t('authChecking') }}</p>
    <form v-else @submit.prevent="connect">
      <label for="auth-server">
        {{ t('authServer') }}
        <input id="auth-server" v-model="serverUrl" inputmode="url" autocomplete="url" required :disabled="busy">
      </label>
      <label v-if="registering" for="auth-invite">
        {{ t('authInvite') }}
        <input id="auth-invite" v-model="invite" autocomplete="off" spellcheck="false" required :disabled="busy">
      </label>
      <label for="auth-username">
        {{ t('authUsername') }}
        <input id="auth-username" v-model="username" autocomplete="username" spellcheck="false" required :disabled="busy">
      </label>
      <label for="auth-password">
        {{ t('authPassword') }}
        <input id="auth-password" v-model="password" type="password" :autocomplete="registering ? 'new-password' : 'current-password'" required :disabled="busy">
      </label>
      <div class="actions">
        <button class="primary" type="submit" :disabled="busy">
          {{ busy ? t('authChecking') : registering ? t('authRegister') : t('authSignIn') }}
        </button>
        <button id="auth-toggle-mode" type="button" :disabled="busy" @click="toggleMode">
          {{ registering ? t('authUsePassword') : t('authUseInvite') }}
        </button>
      </div>
    </form>
  </section>
</template>

<style scoped>
h2 {
  margin-block: 0 var(--space-md);
  font-size: 1.125rem;
}

form, label {
  display: grid;
  gap: var(--space-sm);
}

form {
  gap: var(--space-md);
}

label, .muted {
  color: var(--color-text-secondary);
}

.actions, .account {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
}

.account div {
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

#auth-account {
  font-weight: 600;
}

input, button {
  min-block-size: var(--control-size);
  min-inline-size: 0;
  padding-inline: var(--space-sm);
  border: 1px solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-background);
  color: var(--color-text-primary);
  font: inherit;
}

button:enabled {
  cursor: pointer;
}

button:disabled, input:disabled {
  opacity: 0.65;
}

input:focus-visible, button:focus-visible {
  outline: 2px solid var(--color-focus);
  outline-offset: 2px;
}

.primary, .error {
  border-color: var(--color-focus);
}

p {
  margin: 0;
}

.error {
  margin-block-end: var(--space-md);
  padding-inline-start: var(--space-sm);
  border-inline-start: 2px solid var(--color-focus);
}
</style>
