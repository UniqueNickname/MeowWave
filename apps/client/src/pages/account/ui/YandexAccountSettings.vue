<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { YandexCode } from '../../../shared/platform'
import { CheckCircle, UserRound } from '@lucide/vue'
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  cancelYandexLogin,
  connectYandex,
  disconnectYandex,
  openYandexDevicePage,
  pollYandexLogin,
  startYandexLogin,
  yandexStatus,
} from '../../../shared/platform'
import { UiButton, UiDisclosure, UiField, UiPanel } from '../../../shared/ui'
import { deviceCodeSeconds, devicePollDelay } from '../model/deviceLoginTiming'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const login = ref<string | null>(null)
const deviceLogin = ref(false)
const rememberSupported = ref(false)
const remember = ref(false)
const openBrowserSupported = ref(false)
const configLoaded = ref(false)
const remaining = ref(0)
const copied = ref(false)
let deadline = 0
let nextPollAt = 0
let timer: ReturnType<typeof setInterval> | undefined
let active = true
const code = ref<YandexCode | null>(null)
const token = ref('')
const countdown = computed(() => `${Math.floor(remaining.value / 60)}:${String(remaining.value % 60).padStart(2, '0')}`)
const busy = ref(false)
const error = ref<keyof Messages>()

async function run(action: () => Promise<void>) {
  if (busy.value)
    return
  busy.value = true
  error.value = undefined
  try {
    await action()
  }
  catch (reason) {
    error.value = reason === 'YANDEX_UNAUTHORIZED' ? 'importYandexUnauthorized' : 'importRequestFailed'
  }
  finally {
    busy.value = false
  }
}

async function attach() {
  const value = token.value.trim()
  token.value = ''
  await run(async () => {
    login.value = (await connectYandex(value, rememberSupported.value && remember.value)).login
    stopCode()
  })
}

function stopCode() {
  if (timer !== undefined)
    clearInterval(timer)
  timer = undefined
  code.value = null
  copied.value = false
  remaining.value = 0
}

function tick() {
  if (!active || !code.value)
    return
  const now = Date.now()
  remaining.value = deviceCodeSeconds(deadline, now)
  if (!remaining.value) {
    if (!busy.value) {
      stopCode()
      error.value = 'importYandexCodeExpired'
      void cancelYandexLogin().catch(() => undefined)
    }
    return
  }
  if (!busy.value && now >= nextPollAt)
    void poll()
}

async function start() {
  await run(async () => {
    stopCode()
    const reply = await startYandexLogin(rememberSupported.value && remember.value)
    if (!active) {
      await cancelYandexLogin().catch(() => undefined)
      return
    }
    code.value = reply
    const now = Date.now()
    deadline = now + reply.expires_in * 1000
    nextPollAt = now + devicePollDelay(reply.interval)
    remaining.value = deviceCodeSeconds(deadline, now)
    timer = setInterval(tick, 250)
  })
}

async function poll() {
  await run(async () => {
    if (!code.value)
      return
    const interval = code.value.interval
    try {
      const reply = await pollYandexLogin()
      if (!active)
        return
      if (reply.login) {
        login.value = reply.login
        stopCode()
      }
      else if (reply.pending) {
        nextPollAt = Date.now() + devicePollDelay(reply.retry_after ?? interval)
      }
      else {
        stopCode()
        error.value = 'importYandexUnauthorized'
      }
    }
    catch (reason) {
      if (!active)
        return
      if (reason === 'YANDEX_UNAUTHORIZED' || reason === 'VALIDATION_FAILED') {
        stopCode()
        throw reason
      }
      nextPollAt = Date.now() + devicePollDelay(Math.max(interval, 5))
      throw reason
    }
  })
}

async function cancelLogin() {
  await run(async () => {
    stopCode()
    await cancelYandexLogin()
  })
}

async function copyCode() {
  if (!code.value)
    return
  try {
    await navigator.clipboard.writeText(code.value.user_code)
    copied.value = true
  }
  catch {
    error.value = 'importYandexCopyFailed'
  }
}

async function openDevicePage() {
  try {
    await openYandexDevicePage()
  }
  catch {
    error.value = 'importYandexOpenFailed'
  }
}

async function disconnect() {
  await run(async () => {
    await disconnectYandex()
    login.value = null
    stopCode()
  })
}

onMounted(() => run(async () => {
  const status = await yandexStatus()
  if (!active || !status) return
  login.value = status.login
  deviceLogin.value = status.device_login
  rememberSupported.value = status.remember_supported
  openBrowserSupported.value = status.open_browser_supported
  configLoaded.value = true
}))

onBeforeUnmount(() => {
  active = false
  if (code.value) void cancelYandexLogin().catch(() => undefined)
  stopCode()
  token.value = ''
})
</script>

<template>
  <UiPanel :class="$style.panel" aria-labelledby="account-yandex-heading">
    <h3 id="account-yandex-heading">
      {{ t('importYandexTitle') }}
    </h3>
    <p :class="$style.muted">
      {{ t('accountYandexLinkHint') }}
    </p>
    <div v-if="login" :class="$style.account">
      <UserRound :size="20" aria-hidden="true" />
      <div :class="$style['account-copy']">
        <strong>{{ login }}</strong>
        <span :class="$style.connected" role="status">
          <CheckCircle :size="15" aria-hidden="true" /> {{ t('importYandexAccountConnected') }}
        </span>
      </div>
      <UiButton variant="ghost" :disabled="busy" @click="disconnect">
        {{ t('importYandexDisconnect') }}
      </UiButton>
    </div>
    <template v-else-if="configLoaded">
      <label v-if="rememberSupported">
        <input v-model="remember" type="checkbox" :disabled="busy || !!code">
        {{ t('importYandexRemember') }}
      </label>
      <UiButton v-if="deviceLogin && !code" variant="primary" :disabled="busy" @click="start">
        {{ t('importYandexLogin') }}
      </UiButton>
      <p v-if="configLoaded && !deviceLogin">
        {{ t('importYandexConfigMissing') }}
      </p>
      <div v-if="code" :class="$style.device">
        <p>{{ t('importYandexCodeInstructions') }}</p>
        <strong :class="$style.code">{{ code.user_code }}</strong>
        <div :class="$style['device-actions']">
          <UiButton @click="copyCode">
            {{ t(copied ? 'importYandexCopied' : 'importYandexCopyCode') }}
          </UiButton>
          <UiButton v-if="openBrowserSupported" variant="primary" @click="openDevicePage">
            {{ t('importYandexOpenDevice') }}
          </UiButton>
        </div>
        <p>{{ t('importYandexWaiting', { time: countdown }) }}</p>
        <div :class="$style['device-actions']">
          <UiButton variant="ghost" :disabled="busy" @click="cancelLogin">
            {{ t('importYandexCancelLogin') }}
          </UiButton>
          <UiButton variant="ghost" :disabled="busy" @click="start">
            {{ t('importYandexNewCode') }}
          </UiButton>
        </div>
      </div>
      <UiDisclosure v-if="!code" :label="t('importYandexAdvanced')">
        <form :class="$style.panel" @submit.prevent="attach">
          <UiField id="import-yandex-token" v-model="token" type="password" autocomplete="off" :max-length="4096" :label="t('importYandexToken')" :disabled="busy" />
          <UiButton type="submit" :disabled="busy || !token.trim()">
            {{ t('importYandexConnect') }}
          </UiButton>
        </form>
      </UiDisclosure>
    </template>
    <p v-if="!configLoaded && busy" role="status">
      {{ t('importWorking') }}
    </p>
    <p v-if="error" role="alert" :class="$style.error">
      {{ t(error) }}
    </p>
  </UiPanel>
</template>

<style module lang="scss" src="./LinkedAccount.module.scss" />
