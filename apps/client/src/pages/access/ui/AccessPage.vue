<script setup lang="ts">
import type { AccountSession } from '../../../features/account-session'
import type { AppLocale, Messages } from '../../../shared/i18n'
import { KeyRound, LockKeyhole, Server, UserRound } from '@lucide/vue'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { usePlatformCapabilities } from '../../../shared/platform'
import { BrandMark, UiButton, UiField } from '../../../shared/ui'

const { session } = defineProps<{ session: AccountSession }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { serverUrl, busy, checkingProfile, profileFailed, errorKey } = session
const capabilities = usePlatformCapabilities()
const username = ref('')
const password = ref('')
const confirmation = ref('')
const invite = ref('')
const registering = ref(false)
const showServer = ref(false)
const showDesktopEnrollment = ref(false)
const desktopEnrollment = ref('')

function toggleMode() {
  registering.value = !registering.value
  password.value = ''
  confirmation.value = ''
  invite.value = ''
  desktopEnrollment.value = ''
  showDesktopEnrollment.value = false
  errorKey.value = undefined
}

function toggleDesktopEnrollment() {
  showDesktopEnrollment.value = !showDesktopEnrollment.value
  if (!showDesktopEnrollment.value) desktopEnrollment.value = ''
}

async function submit() {
  if (busy.value || !capabilities.value?.secure_credentials) return
  if (registering.value && password.value !== confirmation.value) {
    errorKey.value = 'authPasswordMismatch'
    return
  }
  await session.connect(username.value, password.value, registering.value ? invite.value.trim() : undefined, !registering.value && showDesktopEnrollment.value ? desktopEnrollment.value.trim() : undefined)
  if (errorKey.value === 'authDesktopEnrollmentRequired') showDesktopEnrollment.value = true
  desktopEnrollment.value = ''
  if (errorKey.value === 'authInvalidUrl' || errorKey.value === 'authUnreachable') showServer.value = true
  password.value = ''
  confirmation.value = ''
}
</script>

<template>
  <main :class="$style.access">
    <div :class="$style.content" :aria-busy="busy">
      <header :class="$style.intro">
        <BrandMark :class="$style.logo" />
        <h1>MeowWave</h1>
        <h2>{{ t(registering ? 'authRegister' : 'authConnectHeading') }}</h2>
      </header>
      <p v-if="errorKey" :class="$style.error" role="alert">
        {{ t(errorKey) }}
      </p>
      <UiButton v-if="profileFailed" @click="session.loadProfile">
        {{ t('authRetry') }}
      </UiButton>
      <p v-else-if="checkingProfile || !capabilities" :class="$style.muted" role="status">
        {{ t('authChecking') }}
      </p>
      <p v-else-if="!capabilities.secure_credentials" :class="$style.error" role="alert">
        {{ t('authCredentialStorageUnavailable') }}
      </p>
      <form v-else :class="[$style.form, { [$style.registration]: registering }]" @submit.prevent="submit">
        <UiField
          v-if="registering" id="auth-invite" v-model="invite" :label="t('authInvite')"
          autocomplete="off" required :disabled="busy"
        >
          <template #icon>
            <KeyRound :size="21" />
          </template>
        </UiField>
        <UiField
          id="auth-username" v-model="username" :label="t('authUsername')" autocomplete="username"
          :inline-label="!registering" required :disabled="busy"
        >
          <template #icon>
            <UserRound :size="22" />
          </template>
        </UiField>
        <UiField
          id="auth-password" :key="String(registering)" v-model="password" type="password"
          :label="t('authPassword')" :autocomplete="registering ? 'new-password' : 'current-password'"
          :inline-label="!registering" required :disabled="busy"
          :reveal-label="t('authShowPassword')" :conceal-label="t('authHidePassword')"
        >
          <template #icon>
            <LockKeyhole :size="21" />
          </template>
        </UiField>
        <UiField
          v-if="registering" id="auth-confirmation" v-model="confirmation" type="password"
          :label="t('authConfirmation')" autocomplete="new-password" required :disabled="busy"
          :reveal-label="t('authShowPassword')" :conceal-label="t('authHidePassword')"
        >
          <template #icon>
            <LockKeyhole :size="21" />
          </template>
        </UiField>
        <div v-if="!registering" v-show="showDesktopEnrollment" id="desktop-enrollment-field" :class="$style.server">
          <UiField
            id="auth-desktop-enrollment" v-model="desktopEnrollment" type="password"
            :label="t('authDesktopEnrollmentCode')" autocomplete="off" :disabled="busy"
            :reveal-label="t('authShowPassword')" :conceal-label="t('authHidePassword')"
          />
          <p :class="$style.note">
            {{ t('authDesktopEnrollmentHint') }}
          </p>
        </div>
        <UiButton type="submit" variant="primary" :class="$style.submit" :disabled="busy">
          {{ busy ? t('authChecking') : t(registering ? 'authRegister' : 'authSignIn') }}
        </UiButton>
        <UiButton id="auth-toggle-mode" :class="$style.mode" variant="ghost" :disabled="busy" @click="toggleMode">
          {{ t(registering ? 'authUsePassword' : 'authUseInvite') }}
        </UiButton>
        <div :class="$style['access-options']">
          <UiButton
            v-if="!registering" id="auth-desktop-toggle" :class="$style['server-toggle']" variant="ghost"
            :aria-expanded="showDesktopEnrollment" aria-controls="desktop-enrollment-field" :disabled="busy"
            @click="toggleDesktopEnrollment"
          >
            <KeyRound :size="16" aria-hidden="true" /> {{ t('authDesktopEnrollmentToggle') }}
          </UiButton>
          <UiButton
            :class="$style['server-toggle']" variant="ghost" :aria-expanded="showServer" aria-controls="server-field"
            :disabled="busy" @click="showServer = !showServer"
          >
            <Server :size="16" aria-hidden="true" /> {{ t('authServer') }}
          </UiButton>
        </div>
        <div v-show="showServer" id="server-field" :class="$style.server">
          <UiField
            id="auth-server" v-model="serverUrl" :label="t('authServer')"
            type="url" autocomplete="url" :required="showServer" :disabled="busy"
          />
        </div>
      </form>
      <p v-if="!registering && !checkingProfile && !profileFailed" :class="$style.note">
        {{ t('authInviteNote') }}
      </p>
    </div>
  </main>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;
@use '../../../shared/styles/breakpoints' as screen;

.access {
  display: grid;
  justify-items: center;
  min-block-size: 100vh;
  min-block-size: 100dvh;
  padding: clamp(3.75rem, 11vh, 7.5rem) var(--space-lg) var(--space-xl);
  background: transparent;
}

.content {
  inline-size: min(100%, 30rem);
  align-self: start;

  @include type.text-align-center;
}

.intro {
  margin-block-end: clamp(1.4rem, 4vh, 2.75rem);
}

.logo {
  @include type.text-style(brand);

  filter: drop-shadow(var(--shadow-accent));
}

:where(.access) h1 {
  margin: 0;

  @include type.text-heading(access-title);
}

:where(.access) h2 {
  margin: var(--space-sm) 0 0;
  color: var(--color-text-secondary);

  @include type.text-style(section);
  @include type.text-weight(medium);
}

.form {
  display: grid;
  gap: var(--space-md);
}

.registration {
  @include type.text-align-start;
}

.submit {
  margin-block-start: var(--space-sm);
  min-block-size: 3.4rem;

  @include type.text-style(body);
}

.mode {
  justify-self: center;
}

.access-options {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: var(--space-xs);
}

.server-toggle {
  min-block-size: var(--control-size);
  justify-self: center;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.server {
  @include type.text-align-start;
}

.muted, .note {
  color: var(--color-text-muted);
}

.note {
  max-inline-size: 26rem;
  margin: var(--space-md) auto 0;

  @include type.text-style(secondary);
}

.error {
  margin: 0 0 var(--space-md);
  color: var(--color-error);
  overflow-wrap: anywhere;
}

@include screen.screen-short {
  .access {
    padding-block-start: 3rem;
  }

  .logo {
    @include type.text-style(brand-compact);
  }

  .intro {
    margin-block-end: var(--space-lg);
  }
}

@include screen.screen-max(phone) {
  .access {
    padding-block-start: 3.25rem;
  }

  .logo {
    @include type.text-style(brand-compact);
  }

  .intro {
    margin-block-end: var(--space-lg);
  }

  .form {
    gap: 0.75rem;
  }
}
</style>
