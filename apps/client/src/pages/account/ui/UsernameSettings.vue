<script setup lang="ts">
import type { AccountSession } from '../../../features/account-session'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Account } from '../../../shared/platform'
import { computed, nextTick, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField } from '../../../shared/ui'

const { account, session } = defineProps<{ account: Account, session: AccountSession }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const editing = ref(false)
const username = ref('')
const password = ref('')
const error = ref<keyof Messages>()
const saved = ref(false)
const nameField = ref<{ focus: () => void }>()
const disabled = computed(() => session.busy.value || Boolean(account.network_reauth_required))
const valid = computed(() => username.value !== account.username
  && username.value.trim() === username.value
  && Array.from(username.value).length > 0
  && Array.from(username.value).length <= 128
  && Array.from(password.value).length >= 12
  && Array.from(password.value).length <= 128)

async function edit() {
  username.value = account.username
  password.value = ''
  saved.value = false
  error.value = undefined
  editing.value = true
  await nextTick()
  nameField.value?.focus()
}

function cancel() {
  editing.value = false
  password.value = ''
  error.value = undefined
}

async function save() {
  if (!valid.value || disabled.value) return
  error.value = undefined
  try {
    error.value = await session.renameUsername(username.value, password.value)
    if (!error.value) {
      cancel()
      saved.value = true
    }
  } finally {
    password.value = ''
  }
}
</script>

<template>
  <div :class="$style.username">
    <UiButton v-if="!editing" id="auth-edit-username" :disabled="disabled" @click="edit">
      {{ t('authChangeUsername') }}
    </UiButton>
    <form v-else id="auth-username-form" :class="$style.form" @submit.prevent="save">
      <p :class="$style.muted">
        {{ t('authUsernameChangeHint') }}
      </p>
      <UiField id="auth-new-username" ref="nameField" v-model="username" :label="t('authUsername')" autocomplete="username" required :max-length="256" :disabled="disabled" />
      <UiField id="auth-current-password" v-model="password" type="password" :label="t('authCurrentPassword')" autocomplete="current-password" required :max-length="256" :disabled="disabled" />
      <div :class="$style.actions">
        <UiButton id="auth-save-username" variant="primary" type="submit" :disabled="disabled || !valid">
          {{ t('authSaveUsername') }}
        </UiButton>
        <UiButton id="auth-cancel-username" variant="ghost" type="button" :disabled="session.busy.value" @click="cancel">
          {{ t('playlistCancel') }}
        </UiButton>
      </div>
      <p v-if="error" role="alert" :class="$style.error">
        {{ t(error) }}
      </p>
    </form>
    <p v-if="saved" role="status" :class="$style.muted">
      {{ t('authUsernameChanged') }}
    </p>
  </div>
</template>

<style module lang="scss">
.username {
  margin-block-end: var(--space-lg);
}

.form {
  display: grid;
  gap: var(--space-md);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.muted {
  color: var(--color-text-secondary);
}

.error {
  color: var(--color-error);
}
</style>
