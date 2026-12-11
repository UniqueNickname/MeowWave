<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogEntry } from '../../../shared/platform'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { UiAlbumCard, UiArtistCard } from '../../../shared/ui'

const props = defineProps<{ entry: Extract<CatalogEntry, { kind: 'artist' | 'release' }>; discography?: boolean }>()
defineEmits<{ open: [destination: CatalogDestination] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const artwork = ref<string | null>(null)
const releaseId = computed(() => props.entry.kind === 'release' ? props.entry.release.id : undefined)
watch(releaseId, (id, _, onCleanup) => {
  artwork.value = null
  if (!id) return
  let active = true
  onCleanup(() => { active = false })
  void readCatalogArtwork('release', id).then((value) => {
    if (active) artwork.value = value
  }).catch(() => { /* artwork is optional */ })
}, { immediate: true })
const subtitle = computed(() => {
  if (props.entry.kind !== 'release') return undefined
  if (props.discography) {
    const release = props.entry.release
    const kind = release.type === 'single' ? 'releaseSingle' : release.type === 'ep' ? 'releaseEp' : release.type === 'album' ? 'trackListAlbum' : 'catalogRelease'
    return [release.release_date?.slice(0, 4), t(kind)].filter(Boolean).join(' · ')
  }
  return [props.entry.release.artists.map(artist => artist.name).join(', '), t('catalogRelease')].filter(Boolean).join(' · ')
})
</script>

<template>
  <UiArtistCard
    v-if="entry.kind === 'artist'" :title="entry.artist.name"
    @open="$emit('open', { kind: 'artist', id: entry.artist.id, title: entry.artist.name })"
  />
  <UiAlbumCard
    v-else :title="entry.release.title" :subtitle="subtitle" :artwork="artwork"
    @open="$emit('open', { kind: 'release', id: entry.release.id, title: entry.release.title, groupId: entry.release.type === 'album' ? entry.release.group_id : undefined, artist: entry.release.artists.map(artist => artist.name).join(', '), year: entry.release.release_date?.slice(0, 4) })"
  />
</template>
