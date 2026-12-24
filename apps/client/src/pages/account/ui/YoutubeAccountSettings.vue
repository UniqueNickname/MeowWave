<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { YoutubeAccountStatus } from '../../../shared/platform'
import { CheckCircle, UserRound } from '@lucide/vue'
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { cancelYoutubeAccount, connectYoutubeAccount, disconnectYoutubeAccount, readYoutubeAccount } from '../../../shared/platform'
import { UiButton, UiPanel } from '../../../shared/ui'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const status = ref<YoutubeAccountStatus>()
const busy = ref(false)
const connecting = ref(false)
const error = ref<keyof Messages>()
let generation = 0
let active = true

async function reload() {
  if (busy.value) return
  busy.value = true
  error.value = undefined
  const request = ++generation
  try {
    const result = await readYoutubeAccount()
    if (active && generation === request) status.value = result
  } catch {
    if (active && generation === request) error.value = 'accountYoutubeLinkFailed'
  } finally {
    if (active && generation === request) busy.value = false
  }
}

async function connect() {
  if (busy.value || !status.value?.configured) return
  busy.value = true
  connecting.value = true
  error.value = undefined
  const request = ++generation
  try {
    const result = await connectYoutubeAccount()
    if (active && generation === request && status.value) status.value = { ...status.value, channel: result.channel }
  } catch {
    if (active && generation === request) error.value = 'accountYoutubeLinkFailed'
  } finally {
    if (active && generation === request) {
      busy.value = false
      connecting.value = false
    }
  }
}

async function cancel() {
  if (!connecting.value) return
  const request = ++generation
  connecting.value = false
  try {
    await cancelYoutubeAccount()
  } catch {
    if (active && generation === request) error.value = 'accountYoutubeLinkFailed'
  } finally {
    if (active && generation === request) busy.value = false
  }
}

async function disconnect() {
  if (busy.value || !status.value?.channel) return
  busy.value = true
  error.value = undefined
  const request = ++generation
  try {
    await disconnectYoutubeAccount()
    if (active && generation === request && status.value) status.value = { ...status.value, channel: null }
  } catch {
    if (active && generation === request) error.value = 'accountYoutubeLinkFailed'
  } finally {
    if (active && generation === request) busy.value = false
  }
}

onMounted(reload)
onBeforeUnmount(() => {
  active = false
  generation++
  if (connecting.value) void cancelYoutubeAccount().catch(() => undefined)
})
</script>

<template>
  <UiPanel :class="$style.panel" aria-labelledby="account-youtube-heading">
    <h3 id="account-youtube-heading">
      YouTube
    </h3>
    <p :class="$style.muted">
      {{ t('accountYoutubeLinkHint') }}
    </p>
    <div v-if="status?.channel" :class="$style.account">
      <UserRound :size="20" aria-hidden="true" />
      <div :class="$style['account-copy']">
        <strong>{{ status.channel.title }}</strong>
        <span :class="$style.connected" role="status">
          <CheckCircle :size="15" aria-hidden="true" /> {{ t('accountYoutubeLinked') }}
        </span>
      </div>
      <UiButton id="account-youtube-disconnect" variant="ghost" :disabled="busy" @click="disconnect">
        {{ t('importYandexDisconnect') }}
      </UiButton>
    </div>
    <template v-else-if="status?.supported && status.configured">
      <UiButton v-if="!connecting" id="account-youtube-connect" variant="primary" :disabled="busy" @click="connect">
        {{ t('accountYoutubeConnect') }}
      </UiButton>
      <template v-else>
        <p role="status">
          {{ t('accountYoutubeWaiting') }}
        </p>
        <UiButton id="account-youtube-cancel" variant="ghost" @click="cancel">
          {{ t('importYandexCancelLogin') }}
        </UiButton>
      </template>
    </template>
    <p v-else-if="status?.supported" :class="$style.muted">
      {{ t('accountYoutubeConfigMissing') }}
    </p>
    <p v-else-if="status" :class="$style.muted">
      {{ t('accountYoutubeUnavailable') }}
    </p>
    <p v-else-if="busy" role="status">
      {{ t('importWorking') }}
    </p>
    <p v-if="error" :class="$style.error" role="alert">
      {{ t(error) }}
    </p>
    <UiButton v-if="error && !status" variant="ghost" :disabled="busy" @click="reload">
      {{ t('authRetry') }}
    </UiButton>
  </UiPanel>
</template>

<style module lang="scss" src="./LinkedAccount.module.scss" />
