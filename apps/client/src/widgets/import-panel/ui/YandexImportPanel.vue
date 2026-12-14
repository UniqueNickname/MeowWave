<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { YandexCode, YandexCollection, YandexSnapshot } from '../../../shared/platform'
import { CheckCircle, Link, Music, RefreshCw, UserRound } from '@lucide/vue'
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
import { UiButton, UiField, UiPanel } from '../../../shared/ui'
import { deviceCodeSeconds, devicePollDelay } from '../model/deviceLoginTiming'
import ImportConfirmation from './ImportConfirmation.vue'
import YandexCollectionCard from './YandexCollectionCard.vue'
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
const collection = ref('')
const snapshot = ref<YandexSnapshot | null>(null)
const snapshotKey = ref('')
const isLikes = ref(false)
const busy = ref(false)
const error = ref('')
const items = computed(() => yandexItems(snapshot.value?.tracks ?? [], snapshotKey.value))
const personalCollections = computed(() => collections.value.filter(item => item.id === 'likes' || item.id === 'wave'))
const playlists = computed(() => collections.value.filter(item => item.id !== 'likes' && item.id !== 'wave'))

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
    collection.value = ''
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

async function loadCollection(id: string) {
  await run(async () => {
    collection.value = id
    snapshot.value = null
    const next = await readYandexTracks(id)
    snapshotKey.value = `${login.value ?? ''}:${id}`
    isLikes.value = id === 'likes'
    snapshot.value = next
  })
}

async function loadPublic() {
  await run(async () => {
    collection.value = ''
    snapshot.value = null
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
    <UiPanel :class="$style.hero">
      <div :class="$style['provider-mark']" aria-hidden="true">
        <Music :size="30" />
      </div>
      <div :class="$style['hero-copy']">
        <h2>{{ t('importYandexTitle') }}</h2>
        <p>{{ t('importYandexDescription') }}</p>
      </div>
      <div v-if="login" :class="$style.account">
        <div :class="$style['account-icon']" aria-hidden="true">
          <UserRound :size="20" />
        </div>
        <div :class="$style['account-copy']">
          <strong>{{ login }}</strong>
          <span :class="$style.connected" role="status">
            <CheckCircle :size="15" aria-hidden="true" />
            {{ t('importYandexAccountConnected') }}
          </span>
        </div>
        <div :class="$style.actions">
          <UiButton :disabled="busy" @click="run(refreshCollections)">
            <RefreshCw :size="16" aria-hidden="true" />
            {{ t('importYandexRefresh') }}
          </UiButton>
          <UiButton variant="ghost" :disabled="busy" @click="disconnect">
            {{ t('importYandexDisconnect') }}
          </UiButton>
        </div>
      </div>
    </UiPanel>
    <template v-if="login">
      <section :class="$style.group" aria-labelledby="import-personal-heading">
        <div :class="$style['group-heading']">
          <h2 id="import-personal-heading">{{ t('importYandexPersonal') }}</h2>
          <p>{{ t('importYandexPersonalHint') }}</p>
        </div>
        <div :class="$style.grid">
          <YandexCollectionCard
            v-for="item in personalCollections" :key="item.id"
            :title="t(item.id === 'likes' ? 'importYandexLikes' : 'importYandexWave')"
            :description="t(item.id === 'likes' ? 'importYandexLikesHint' : 'importYandexWaveHint')"
            :kind="item.id === 'likes' ? 'likes' : 'wave'"
            :action="t('importYandexPreview')" :disabled="busy" :selected="collection === item.id"
            @open="loadCollection(item.id)"
          />
        </div>
      </section>
      <section :class="$style.group" aria-labelledby="import-playlists-heading">
        <div :class="$style['group-heading']">
          <h2 id="import-playlists-heading">{{ t('importYandexPlaylists') }}</h2>
          <p>{{ t('importYandexPlaylistsCount', { count: playlists.length }) }}</p>
        </div>
        <div v-if="playlists.length" :class="$style.grid">
          <YandexCollectionCard
            v-for="item in playlists" :key="item.id"
            :title="item.title" :description="item.count === null ? t('importYandexPlaylistHint') : t('importYandexTrackCount', { count: item.count })"
            kind="playlist" :action="t('importYandexPreview')" :disabled="busy" :selected="collection === item.id"
            @open="loadCollection(item.id)"
          />
        </div>
        <p v-else-if="!busy">{{ t('importYandexNoPlaylists') }}</p>
      </section>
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
    <UiPanel :class="$style.group">
      <div :class="$style['group-heading']">
        <h2>{{ t('importYandexPublicHeading') }}</h2>
        <p>{{ t('importYandexPublicHint') }}</p>
      </div>
      <form :class="$style['public-form']" @submit.prevent="loadPublic">
        <UiField id="import-yandex-url" v-model="url" type="url" :label="t('importYandexPublic')" :disabled="busy" />
        <UiButton type="submit" :disabled="busy || !url.trim()">
          <Link :size="16" aria-hidden="true" />
          {{ t('importYandexPreview') }}
        </UiButton>
      </form>
    </UiPanel>
    <p v-if="busy && !code" role="status">
      {{ t('importWorking') }}
    </p>
    <p v-if="error" role="alert">
      {{ t(error) }}
    </p>
    <section v-if="snapshot" :class="$style.group" aria-labelledby="import-snapshot-heading">
      <h2 id="import-snapshot-heading">{{ t('importYandexPreview') }}</h2>
      <p>{{ t('importYandexSnapshot', { title: isLikes ? t('importYandexLikes') : snapshot.title, count: items.length, omitted: snapshot.omitted }) }}</p>
      <p v-if="!items.length">{{ t('importErrorEmpty') }}</p>
      <ImportConfirmation v-else :key="snapshotKey" source="yandex" :items="items" :initial-title="isLikes ? t('importYandexLikesPlaylistTitle') : snapshot.title" />
    </section>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: grid;
  gap: var(--space-lg);
}

.hero {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  align-items: center;
  gap: var(--space-md);
}

.provider-mark {
  display: grid;
  place-items: center;
  inline-size: 4rem;
  aspect-ratio: 1;
  border-radius: var(--radius-panel);
  background: var(--fill-accent);
  color: var(--color-on-accent);
}

.hero-copy, .account-copy, .group-heading, .group {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.hero-copy h2, .hero-copy p, .group h2, .group p {
  margin: 0;
}

.hero-copy h2 {
  @include type.text-style(title);
  @include type.text-weight(bold);
}

.hero-copy p, .group-heading p {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.account {
  display: flex;
  grid-column: 1 / -1;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-md);
  padding-block-start: var(--space-md);
  border-block-start: var(--border-width) solid var(--color-panel-border);
}

.account-icon {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: 2.75rem;
  aspect-ratio: 1;
  border-radius: var(--radius-pill);
  background: var(--color-field);
  color: var(--color-accent);
}

.account-copy {
  flex: 1;
  overflow-wrap: anywhere;
}

.connected {
  display: flex;
  align-items: center;
  gap: var(--space-xs);
  color: var(--color-success, var(--color-accent));

  @include type.text-style(compact);
}

.group {
  gap: var(--space-md);
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 16rem), 1fr));
  gap: var(--space-md);
}

.public-form {
  display: flex;
  flex-wrap: wrap;
  align-items: end;
  gap: var(--space-sm);
}

.public-form > :first-child {
  flex: 1 1 16rem;
  min-inline-size: 0;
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
