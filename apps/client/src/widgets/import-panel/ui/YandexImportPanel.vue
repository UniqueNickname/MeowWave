<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { YandexCode, YandexCollection, YandexSnapshot } from '../../../shared/platform'
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { yandexItems } from '../../../features/import-collection'
import {
  connectYandex,
  disconnectYandex,
  pollYandexLogin,
  readYandexCollections,
  readYandexPlaylist,
  readYandexTracks,
  startYandexLogin,
  yandexStatus,
} from '../../../shared/platform'
import { UiButton, UiField, UiSelect } from '../../../shared/ui'
import ImportConfirmation from './ImportConfirmation.vue'
import YandexSavedPanel from './YandexSavedPanel.vue'

const PUBLIC_LINK_SUFFIX = /[?#]/

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const login = ref<string | null>(null)
const deviceLogin = ref(false)
const rememberSupported = ref(false)
const remember = ref(false)
const code = ref<YandexCode | null>(null)
const token = ref('')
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
    code.value = null
    snapshot.value = null
    await refreshCollections()
  })
}

async function start() {
  await run(async () => {
    code.value = await startYandexLogin(rememberSupported.value && remember.value)
  })
}

async function poll() {
  await run(async () => {
    const reply = await pollYandexLogin()
    if (reply.login) {
      login.value = reply.login
      code.value = null
      snapshot.value = null
      await refreshCollections()
    }
  })
}

async function disconnect() {
  await run(async () => {
    await disconnectYandex()
    login.value = null
    code.value = null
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
  if (login.value)
    await refreshCollections()
}))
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
      <div v-if="code" :class="$style.panel">
        <p>{{ t('importYandexCodeInstructions') }}</p>
        <strong>{{ code.user_code }}</strong>
        <UiButton :disabled="busy" @click="poll">
          {{ t('importYandexCheckLogin') }}
        </UiButton>
        <UiButton variant="ghost" :disabled="busy" @click="start">
          {{ t('importYandexNewCode') }}
        </UiButton>
      </div>
      <form :class="$style.panel" @submit.prevent="attach">
        <UiField id="import-yandex-token" v-model="token" type="password" autocomplete="off" :max-length="4096" :label="t('importYandexToken')" :disabled="busy" />
        <UiButton type="submit" :disabled="busy || !token.trim()">
          {{ t('importYandexConnect') }}
        </UiButton>
      </form>
    </template>
    <form :class="$style.panel" @submit.prevent="loadPublic">
      <UiField id="import-yandex-url" v-model="url" type="url" :label="t('importYandexPublic')" :disabled="busy" />
      <UiButton type="submit" :disabled="busy || !url.trim()">
        {{ t('importYandexRead') }}
      </UiButton>
    </form>
    <p v-if="busy" role="status">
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
.panel {
  display: grid;
  gap: var(--space-sm);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
