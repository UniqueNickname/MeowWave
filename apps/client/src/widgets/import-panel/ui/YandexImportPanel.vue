<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { YandexCode, YandexCollection, YandexSnapshot } from '../../../shared/platform'
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { yandexItems } from '../../../features/import-collection'
import {
  cancelYandexLogin,
  connectYandex,
  disconnectYandex,
  openYandexDevicePage,
  pollYandexLogin,
  readYandexCollections,
  readYandexPlaylist,
  readYandexTracks,
  startYandexLogin,
  yandexStatus,
} from '../../../shared/platform'
import { UiButton, UiField, UiSelect } from '../../../shared/ui'
import { deviceCodeSeconds, devicePollDelay } from '../model/deviceLoginTiming'
import ImportConfirmation from './ImportConfirmation.vue'
import YandexSavedPanel from './YandexSavedPanel.vue'

const PUBLIC_LINK_SUFFIX = /[?#]/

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
const url = ref('')
const collections = ref<YandexCollection[]>([])
const collection = ref('likes')
const snapshot = ref<YandexSnapshot | null>(null)
const snapshotKey = ref('')
const isLikes = ref(false)
const busy = ref(false)
const error = ref('')
const items = computed(() => yandexItems(snapshot.value?.tracks ?? [], snapshotKey.value))
const collectionOptions = computed(() => collections.value.map(item => ({
  value: item.id,
  label: item.id === 'likes' ? t('importYandexLikes') : item.id === 'wave' ? t('importYandexWave') : `${item.title}${item.count === null ? '' : ` · ${item.count}`}`,
})))

async function run(action: () => Promise<void>) {
  if (busy.value)
    return
  busy.value = true
  error.value = ''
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

async function refreshCollections() {
  const data = await readYandexCollections()
  collections.value = data.collections
  if (!data.collections.some(item => item.id === collection.value))
    collection.value = data.collections[0]?.id ?? ''
}

async function attach() {
  const value = token.value.trim()
  token.value = ''
  await run(async () => {
    login.value = (await connectYandex(value, rememberSupported.value && remember.value)).login
    stopCode()
    snapshot.value = null
    await refreshCollections()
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
    if (!active)
      return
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
        snapshot.value = null
        await refreshCollections()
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
    snapshot.value = null
    collections.value = []
  })
}

async function loadCollection() {
  await run(async () => {
    const next = await readYandexTracks(collection.value)
    snapshotKey.value = `${login.value ?? ''}:${collection.value}`
    isLikes.value = collection.value === 'likes'
    snapshot.value = next
  })
}

async function loadPublic() {
  await run(async () => {
    const next = await readYandexPlaylist(url.value.trim())
    snapshotKey.value = url.value.trim().split(PUBLIC_LINK_SUFFIX)[0] ?? ''
    isLikes.value = false
    snapshot.value = next
  })
}

onMounted(() => run(async () => {
  const status = await yandexStatus()
  login.value = status.login
  deviceLogin.value = status.device_login
  rememberSupported.value = status.remember_supported
  openBrowserSupported.value = status.open_browser_supported
  configLoaded.value = true
  if (login.value)
    await refreshCollections()
}))

onBeforeUnmount(() => {
  active = false
  stopCode()
})
</script>

<template>
  <section :class="$style.panel" :aria-label="t('importYandexTitle')">
    <p>{{ t('importYandexDescription') }}</p>
    <template v-if="login">
      <p role="status">
        {{ t('importYandexConnected', { login }) }}
      </p>
      <div :class="$style.actions">
        <UiButton :disabled="busy" @click="run(refreshCollections)">
          {{ t('importYandexRefresh') }}
        </UiButton>
        <UiButton variant="ghost" :disabled="busy" @click="disconnect">
          {{ t('importYandexDisconnect') }}
        </UiButton>
      </div>
      <UiSelect v-if="collectionOptions.length" id="import-yandex-collection" v-model="collection" :options="collectionOptions" :disabled="busy" :label="t('importYandexCollection')" />
      <UiButton v-if="collectionOptions.length" :disabled="busy || !collection" @click="loadCollection">
        {{ t('importYandexRead') }}
      </UiButton>
      <YandexSavedPanel :key="login" />
    </template>
    <template v-else>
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
      <details v-if="!code">
        <summary>{{ t('importYandexAdvanced') }}</summary>
        <form :class="$style.panel" @submit.prevent="attach">
          <UiField id="import-yandex-token" v-model="token" type="password" autocomplete="off" :max-length="4096" :label="t('importYandexToken')" :disabled="busy" />
          <UiButton type="submit" :disabled="busy || !token.trim()">
            {{ t('importYandexConnect') }}
          </UiButton>
        </form>
      </details>
    </template>
    <form :class="$style.panel" @submit.prevent="loadPublic">
      <UiField id="import-yandex-url" v-model="url" type="url" :label="t('importYandexPublic')" :disabled="busy" />
      <UiButton type="submit" :disabled="busy || !url.trim()">
        {{ t('importYandexRead') }}
      </UiButton>
    </form>
    <p v-if="busy && !code" role="status">
      {{ t('importWorking') }}
    </p>
    <p v-if="error" role="alert">
      {{ t(error) }}
    </p>
    <template v-if="snapshot">
      <p>{{ t('importYandexSnapshot', { title: isLikes ? t('importYandexLikes') : snapshot.title, count: items.length, omitted: snapshot.omitted }) }}</p>
      <p v-if="!items.length">{{ t('importErrorEmpty') }}</p>
      <ImportConfirmation v-else :key="snapshotKey" source="yandex" :items="items" :initial-title="isLikes ? t('importYandexLikes') : snapshot.title" :likes="isLikes" />
    </template>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: grid;
  gap: var(--space-sm);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.device {
  display: grid;
  justify-items: center;
  gap: var(--space-md);
  padding: var(--space-lg);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-field);

  @include type.text-align-center;
}

.code {
  @include type.text-style(title);
  @include type.text-weight(bold);
  @include type.text-tabular;
  @include type.text-device-code-spacing;

  overflow-wrap: anywhere;
  user-select: all;
}

.device-actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: var(--space-sm);
}
</style>
