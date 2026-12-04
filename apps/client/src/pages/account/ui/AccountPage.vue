<script setup lang="ts">
import type { AccountSession } from '../../../features/account-session'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Account } from '../../../shared/platform'
import { LogOut } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { AccountDevices } from '../../../features/manage-devices'
import { UiButton, UiPanel } from '../../../shared/ui'

const { account, session } = defineProps<{ account: Account; session: AccountSession }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { busy, errorKey } = session
</script>

<template>
  <UiPanel :class="$style.profile" aria-labelledby="auth-account">
    <h2 id="auth-account">
      {{ account.username }}
    </h2>
    <p v-if="account.status === 'must_change_password'" :class="$style.muted">
      {{ t('authPasswordRequired') }}
    </p>
    <AccountDevices v-if="account.status === 'active'" @expired="session.loadProfile" />
    <p v-if="errorKey" role="alert" :class="$style.error">
      {{ t(errorKey) }}
    </p>
    <UiButton id="auth-signout" :disabled="busy" @click="session.logout">
      <LogOut :size="18" aria-hidden="true" /> {{ t('authSignOut') }}
    </UiButton>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

:where(.profile) h2 {
  overflow-wrap: anywhere;

  @include type.text-style(section);

  margin-block: 0 var(--space-md);
}

.muted {
  color: var(--color-text-secondary);
}

.error {
  color: var(--color-error);
}
</style>
