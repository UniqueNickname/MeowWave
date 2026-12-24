<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { YandexCollection, YandexSnapshot } from '../../../shared/platform'
import { CheckCircle, Link, Music, RefreshCw, UserRound } from '@lucide/vue'
import { computed, nextTick, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { yandexItems } from '../../../features/import-collection'
import {
  readYandexCollections,
  readYandexPlaylist,
  readYandexTracks,
  yandexStatus,
} from '../../../shared/platform'
import { UiButton, UiField, UiPanel } from '../../../shared/ui'
import ImportConfirmation from './ImportConfirmation.vue'
import YandexCollectionCard from './YandexCollectionCard.vue'
import YandexSavedPanel from './YandexSavedPanel.vue'

const emit = defineEmits<{ openAccount: [] }>()
const PUBLIC_LINK_SUFFIX = /[?#]/

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const login = ref<string | null>(null)
const configLoaded = ref(false)
const url = ref('')
const collections = ref<YandexCollection[]>([])
const collection = ref('')
const snapshot = ref<YandexSnapshot | null>(null)
const previewSection = ref<HTMLElement | null>(null)
const snapshotKey = ref('')
const isLikes = ref(false)
const busy = ref(false)
const error = ref('')
const items = computed(() => yandexItems(snapshot.value?.tracks ?? [], snapshotKey.value))
const sourceAlbums = computed(() => Object.fromEntries(items.value.flatMap((item, position) => {
  const album = snapshot.value?.tracks[position]?.album
  return album ? [[item.line_id, album]] : []
})))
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
    if (reason === 'YANDEX_UNAUTHORIZED') {
      login.value = null
      configLoaded.value = true
      collections.value = []
      snapshot.value = null
    }
    else error.value = 'importRequestFailed'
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

async function loadCollection(id: string) {
  await run(async () => {
    collection.value = id
    snapshot.value = null
    const next = await readYandexTracks(id)
    snapshotKey.value = `${login.value ?? ''}:${id}`
    isLikes.value = id === 'likes'
    snapshot.value = next
    await nextTick()
    previewSection.value?.scrollIntoView?.({ block: 'start' })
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
    await nextTick()
    previewSection.value?.scrollIntoView?.({ block: 'start' })
  })
}

onMounted(() => run(async () => {
  const status = await yandexStatus()
  login.value = status.login
  configLoaded.value = true
  if (login.value)
    await refreshCollections()
}))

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
        </div>
      </div>
    </UiPanel>
    <section v-if="snapshot" ref="previewSection" :class="$style.group" aria-labelledby="import-snapshot-heading">
      <h2 id="import-snapshot-heading">
        {{ t('importYandexPreview') }}
      </h2>
      <p>{{ t('importYandexSnapshot', { title: isLikes ? t('importYandexLikes') : snapshot.title, count: items.length, omitted: snapshot.omitted }) }}</p>
      <p v-if="!items.length">
        {{ t('importErrorEmpty') }}
      </p>
      <ImportConfirmation v-else :key="snapshotKey" source="yandex" :items="items" :source-albums="sourceAlbums" :initial-title="isLikes ? t('importYandexLikesPlaylistTitle') : snapshot.title" />
    </section>
    <template v-if="login">
      <section :class="$style.group" aria-labelledby="import-personal-heading">
        <div :class="$style['group-heading']">
          <h2 id="import-personal-heading">
            {{ t('importYandexPersonal') }}
          </h2>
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
          <h2 id="import-playlists-heading">
            {{ t('importYandexPlaylists') }}
          </h2>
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
        <p v-else-if="!busy">
          {{ t('importYandexNoPlaylists') }}
        </p>
      </section>
      <YandexSavedPanel :key="login" />
    </template>
    <UiPanel v-else-if="configLoaded" :class="$style.group">
      <p>{{ t('accountYandexImportLink') }}</p>
      <UiButton id="import-yandex-account-settings" variant="ghost" @click="emit('openAccount')">
        {{ t('settingsAccount') }}
      </UiButton>
    </UiPanel>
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
    <p v-if="busy" role="status">
      {{ t('importWorking') }}
    </p>
    <p v-if="error" role="alert">
      {{ t(error) }}
    </p>
  </section>
</template>

<style module lang="scss" src="./YandexImportPanel.module.scss"></style>
