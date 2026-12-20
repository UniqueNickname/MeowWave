<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogEntry, DiscoveryDestination } from '../../../shared/platform'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { artworkChoiceRevision, readArtworkOverride } from '../../../shared/platform'
import { readCatalogArtwork, releaseDestination } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { retryOptionalArtwork } from '../../../shared/platform/optionalArtwork'
import { UiAlbumCard, UiArtistCard } from '../../../shared/ui'
import { artistDestination } from '../model/destinations'

const props = defineProps<{ entry: Extract<CatalogEntry, { kind: 'artist' | 'release' }>; discography?: boolean; releaseDate?: boolean; playLabel?: string; artistSubtitle?: string; localArtworkOnly?: boolean }>()
defineEmits<{ open: [destination: CatalogDestination | DiscoveryDestination]; play: [] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const artwork = ref<string | null>(null)
const releaseId = computed(() => props.entry.kind === 'release' ? props.entry.release.id : undefined)
const target = computed(() => props.entry.kind === 'release'
  ? { kind: 'release' as const, id: props.entry.release.id }
  : { kind: 'artist' as const, id: props.entry.artist.id })
const revision = computed(() => artworkChoiceRevision(target.value))
const discoveryArtwork = computed(() => props.entry.kind === 'release' ? props.entry.release.discovery_artwork : props.entry.artist.artwork)
watch([target, releaseId, discoveryArtwork, () => props.localArtworkOnly, revision], ([entity, id, url, localOnly, changed], _, onCleanup) => {
  artwork.value = null
  onCleanup(retryOptionalArtwork(async () => {
    if (!id || props.discography && url) {
      const selected = await readArtworkOverride(entity, Boolean(localOnly) || !changed, false).catch(() => null)
      if (selected?.artwork || selected?.locked) return selected.artwork
    }
    if (props.discography && url) {
      const cover = await readDiscoveryArtwork(url, localOnly).catch(() => null)
      if (cover) return cover
    }
    const local = id ? await readCatalogArtwork('release', id, false, localOnly).catch(() => null) : null
    return local ?? (url && !props.discography ? await readDiscoveryArtwork(url, localOnly).catch(() => null) : null)
  }, (value) => { artwork.value = value }))
}, { immediate: true })
const subtitle = computed(() => {
  if (props.entry.kind !== 'release') return undefined
  if (props.releaseDate) {
    const { artists, release_date: date, type } = props.entry.release
    const day = date ? new Date(`${date  }T00:00:00Z`) : undefined
    const label = type === 'single' ? 'releaseSingle' : type === 'ep' ? 'releaseEp' : 'trackListAlbum'
    return [
      artists.map(artist => artist.name).join(', '), t(label),
      day && !Number.isNaN(day.getTime()) ? day.toLocaleDateString(locale.value, { dateStyle: 'medium', timeZone: 'UTC' }) : undefined,
    ].filter(Boolean).join(' · ')
  }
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
    v-if="entry.kind === 'artist'" :title="entry.artist.name" :subtitle="artistSubtitle" :artwork="artwork" :play-label="playLabel"
    @open="$emit('open', artistDestination(entry.artist))" @play="$emit('play')"
  />
  <UiAlbumCard
    v-else :title="entry.release.title" :subtitle="subtitle" :artwork="artwork" :play-label="playLabel"
    @open="$emit('open', releaseDestination(entry.release, artwork))" @play="$emit('play')"
  />
</template>
