<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidRecommendation, AndroidStation, AndroidTrack } from '../../../shared/platform'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import AndroidPersonalLibrary from './AndroidPersonalLibrary.vue'
import AndroidRecentShelf from './AndroidRecentShelf.vue'
import AndroidRecommendationsHome from './AndroidRecommendationsHome.vue'

defineProps<{ offline?: boolean, count: number, likes: number, downloads: number }>()
defineEmits<{ station: [station: AndroidStation, autoPlay?: boolean], collection: [collection: AndroidRecommendation, title: string], radio: [], history: [], track: [row: AndroidTrack], liked: [], saved: [], playlists: [], playlist: [id: string, title: string], artist: [id: string, name: string], release: [id: string, title: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const tabs = ['overview','radio','newReleases','playlists'] as const
const tab = ref<typeof tabs[number]>('overview')
</script>

<template>
  <div :class="$style.home">
    <nav :class="$style.tabs" :aria-label="t('androidMobile.home')">
      <button v-for="item in tabs" :key="item" type="button" :aria-pressed="tab === item" :aria-label="t(item === 'radio' ? 'androidPersonal.radioCategory' : item === 'playlists' ? 'androidMobile.playlists' : `androidPersonal.${item}`)" @click="tab = item">
        {{ t(item === 'radio' || item === 'playlists' ? `androidMobile.${item}` : `androidPersonal.${item}`) }}
      </button>
    </nav>
    <AndroidRecentShelf v-if="tab === 'overview'" :offline="offline" @track="row => $emit('track',row)" @history="$emit('history')" @playlist="(id,title)=>$emit('playlist',id,title)" @artist="(id,name)=>$emit('artist',id,name)" @release="(id,title)=>$emit('release',id,title)" />
    <AndroidPersonalLibrary v-if="tab === 'playlists'" :home="true" :count="count" :likes="likes" :downloads="downloads" @liked="$emit('liked')" @saved="$emit('saved')" @playlists="$emit('playlists')" @playlist="(id,title)=>$emit('playlist',id,title)" @artist="(id,name)=>$emit('artist',id,name)" @release="(id,title)=>$emit('release',id,title)" />
    <AndroidRecommendationsHome :offline="offline" :category="tab" @station="(station,play)=>$emit('station',station,play)" @collection="(collection,title)=>$emit('collection',collection,title)" @radio="$emit('radio')" @release="(id,title)=>$emit('release',id,title)" />
    <AndroidRecentShelf v-if="tab === 'radio'" :offline="offline" frequent @track="row => $emit('track',row)" @history="$emit('history')" @playlist="(id,title)=>$emit('playlist',id,title)" @artist="(id,name)=>$emit('artist',id,name)" @release="(id,title)=>$emit('release',id,title)" />
    <AndroidPersonalLibrary v-if="tab === 'overview'" :home="true" :count="count" :likes="likes" :downloads="downloads" @liked="$emit('liked')" @saved="$emit('saved')" @playlists="$emit('playlists')" @playlist="(id,title)=>$emit('playlist',id,title)" @artist="(id,name)=>$emit('artist',id,name)" @release="(id,title)=>$emit('release',id,title)" />
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.home {
  display: grid;
  gap: 14px;
  min-inline-size: 0;
}

.tabs {
  display: flex;
  min-inline-size: 0;
  overflow-x: auto;
  scrollbar-width: none;
  margin-inline-end: -16px;
  padding-inline-end: 16px;
}

.tabs button {
  flex: none;
  min-block-size: 48px;
  padding-inline: 8px;
  border: 0;
  color: var(--color-text-secondary);
  background: transparent;

  @include type.text-style(action);
}

.tabs button + button {
  margin-inline-start: 4px;
}

.tabs button[aria-pressed='true'] {
  color: var(--color-accent);
}
</style>
