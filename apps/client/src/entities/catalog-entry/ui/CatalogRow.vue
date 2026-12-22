<script setup lang="ts">
import type { ComponentPublicInstance } from 'vue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogEntry, DiscoveryDestination, DownloadItem } from '../../../shared/platform'
import { Disc3, UserRound } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { artworkChoiceRevision, readArtworkOverride } from '../../../shared/platform'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { UiDisclosure, UiTrackRow } from '../../../shared/ui'
import { artistDestination } from '../model/destinations'
import { useTrackMetadata, useTrackMetadataStore } from '../model/metadataStore'
import { queueRowArtwork, rowArtworkCache, useRowVisibility } from '../model/rowArtwork'

const props = defineProps<{ entry: CatalogEntry; compact?: boolean; navigable?: boolean; playLabel?: string; disabled?: boolean; active?: boolean; playing?: boolean; resolving?: boolean; position?: number; addedAt?: number; showAdded?: boolean; album?: string; localArtworkOnly?: boolean; hidePlacement?: boolean; download?: DownloadItem; discoveryArtwork?: string; preferKnownArtwork?: boolean; albumArtwork?: { releaseId?: string; url?: string } }>()
const emit = defineEmits<{ openArtist: [destination: CatalogDestination | DiscoveryDestination]; play: [] }>()
const recording = useTrackMetadata(() => props.entry.kind === 'recording' ? props.entry.recording : undefined)
const artwork = ref<string | null>(null)
const row = ref<HTMLElement | ComponentPublicInstance | null>(null)
const visible = useRowVisibility(row)
const store = useTrackMetadataStore()
const owner = store ?? {}
const profile = () => store?.scope() ?? ''
const artworkKind = computed(() => props.entry.kind)
const artworkId = computed(() => props.entry.kind === 'artist' ? props.entry.artist.id : props.entry.kind === 'release' ? props.entry.release.id : recording.value?.id ?? props.entry.recording.id)
const artworkUrl = computed(() => props.entry.kind === 'artist' ? props.entry.artist.artwork
  : props.entry.kind === 'release' ? props.entry.release.discovery_artwork
    : props.discoveryArtwork ?? recording.value?.metadata?.artwork_url)
const overrideTarget = computed(() => ({ kind: artworkKind.value, id: artworkId.value }))
const overrideRevision = computed(() => artworkChoiceRevision(overrideTarget.value))
const fallbackReleaseId = computed(() => props.albumArtwork
  ? recording.value?.metadata?.release_id ?? props.albumArtwork.releaseId
  : undefined)
const fallbackUrl = computed(() => props.albumArtwork?.url)
const fallbackRevision = computed(() => fallbackReleaseId.value
  ? artworkChoiceRevision({ kind: 'release', id: fallbackReleaseId.value })
  : 0)
const artworkKey = computed(() => JSON.stringify([artworkKind.value, artworkId.value, artworkUrl.value, overrideRevision.value,
  fallbackReleaseId.value, fallbackUrl.value, fallbackRevision.value]))
watch([artworkKey, profile, visible, () => props.active, () => props.localArtworkOnly], ([key, scope, shown, playing, localOnly], previous, onCleanup) => {
  const kind = artworkKind.value
  const id = artworkId.value
  const url = artworkUrl.value
  const changed = overrideRevision.value
  const releaseId = fallbackReleaseId.value
  const albumUrl = fallbackUrl.value
  const hasAlbum = Boolean(releaseId || albumUrl)
  if (!previous || previous[0] !== key || previous[1] !== scope) artwork.value = null
  const cache = rowArtworkCache(owner, scope)
  const saved = cache.get(key)
  if (saved) {
    artwork.value = saved
    return
  }
  if (!shown && !playing) return
  let active = true
  let timer: ReturnType<typeof setTimeout> | undefined
  let attempt = 0
  onCleanup(() => { active = false; clearTimeout(timer) })
  const relevant = () => active && profile() === scope
  async function load() {
    const value = await queueRowArtwork(async () => {
      if (kind === 'artist' || ((kind === 'release' || kind === 'recording') && Boolean((props.preferKnownArtwork && url) || hasAlbum))) {
        const selected = await readArtworkOverride({ kind, id }, Boolean(localOnly) || (kind !== 'recording' && !changed), false).catch(() => null)
        if (selected?.artwork || selected?.locked || !relevant()) return selected?.artwork ?? null
      }
      const local = kind === 'artist' ? null
        : await readCatalogArtwork(kind, id, false, localOnly || Boolean(props.preferKnownArtwork && url) || hasAlbum).catch(() => null)
      if (local || !relevant()) return local
      const known = url && (!localOnly || props.preferKnownArtwork || hasAlbum) ? await readDiscoveryArtwork(url, localOnly).catch(() => null) : null
      if (known || !relevant()) return known
      if (releaseId) {
        const selection = await readArtworkOverride({ kind: 'release', id: releaseId }, Boolean(localOnly), false).catch(() => null)
        if (selection?.artwork || selection?.locked || !relevant()) return selection?.artwork ?? null
      }
      if (albumUrl) {
        const cover = await readDiscoveryArtwork(albumUrl, localOnly).catch(() => null)
        if (cover || !relevant()) return cover
      }
      if (releaseId) {
        const cover = await readCatalogArtwork('release', releaseId, false, localOnly).catch(() => null)
        if (cover || !relevant()) return cover
      }
      if (!localOnly && ((props.preferKnownArtwork && url) || hasAlbum) && kind !== 'artist' && relevant()) {
        return readCatalogArtwork(kind, id).catch(() => null)
      }
      return known
    }, relevant)
    if (!relevant()) return
    if (value) {
      cache.set(key, value)
      artwork.value = value
    } else if (!localOnly && attempt++ < 2) {
      timer = setTimeout(load, 5_000 * attempt)
    }
  }
  void load()
}, { immediate: true })
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const versions: Record<string, keyof Messages> = {
  live: 'catalogVersionLive',
  remix: 'catalogVersionRemix',
  acoustic: 'catalogVersionAcoustic',
}
const reportState = {
  available: 'deviceFileAvailable',
  missing: 'deviceFileMissing',
  removed: 'deviceFileRemoved',
} as const

const albumDestination = computed<CatalogDestination | DiscoveryDestination | undefined>(() => {
  const metadata = recording.value?.metadata
  if (props.hidePlacement || !metadata?.album_title) return undefined
  if (metadata.release_id) return { kind: 'release', id: metadata.release_id, title: metadata.album_title }
  if (metadata.discovery_album_id) return { kind: 'discovery', scope: 'release', id: metadata.discovery_album_id, title: metadata.album_title }
  return undefined
})
const addedDate = computed(() => typeof props.addedAt === 'number' && Number.isFinite(props.addedAt)
  ? new Date(props.addedAt).toLocaleDateString(locale.value, { dateStyle: 'medium' }) : undefined)

function reportDate(value: string) {
  const date = new Date(value)
  return Number.isNaN(date.getTime()) ? t('deviceReportTimeUnknown')
    : date.toLocaleString(locale.value, { dateStyle: 'medium', timeStyle: 'short' })
}

function duration(milliseconds: number) {
  const seconds = Math.floor(milliseconds / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <UiTrackRow
    v-if="entry.kind === 'recording' && recording" ref="row" :compact="compact"
    :title="recording.title" :artwork="artwork" :position="position" :album="album ?? recording.metadata?.album_title ?? download?.album ?? undefined" :playing="playing"
    :show-added="showAdded" :added-at="addedDate"
    :duration="recording.duration_ms != null ? duration(recording.duration_ms) : download?.duration_ms != null ? duration(download.duration_ms) : undefined"
    :play-label="playLabel" :disabled="disabled" :active="active" :resolving="resolving" @play="$emit('play')"
  >
    <template v-if="navigable && albumDestination" #album>
      <button type="button" :class="$style['artist-link']" @click="emit('openArtist', albumDestination)">
        {{ albumDestination.title }}
      </button>
    </template>
    <template #title>
      <span v-if="!hidePlacement && recording.disc && recording.position" :class="$style.duration">{{ recording.disc }}.{{ recording.track_number ?? recording.position }} · </span>{{ recording.title }}
      <span v-if="Object.hasOwn(versions, recording.version_kind)" :class="$style.version">{{ t(versions[recording.version_kind]!) }}</span>
    </template>
    <template #subtitle>
      <button v-if="!recording.artists.length && navigable && recording.metadata?.discovery_artist_id && recording.metadata.artist_label" type="button" :class="$style['artist-link']" @click="emit('openArtist', { kind: 'discovery', scope: 'artist', id: recording.metadata.discovery_artist_id, title: recording.metadata.artist_label })">
        {{ recording.metadata.artist_label }}
      </button>
      <span v-else-if="!recording.artists.length">{{ recording.metadata?.artist_label ?? download?.artist }}</span>
      <span v-else-if="navigable" :class="$style.artists">
        <button v-for="artist in recording.artists" :key="artist.id" type="button" @click="emit('openArtist', artistDestination(artist))">
          {{ artist.name }}
        </button>
      </span>
      <span v-else>{{ recording.artists.map(artist => artist.name).join(', ') }}</span>
    </template>
    <template v-if="entry.device_reports?.length" #details>
      <UiDisclosure :label="t('deviceFileReports')" :class="$style.reports" compact>
        <dl>
          <div v-for="report in entry.device_reports" :key="report.device_id">
            <dt>{{ report.device_id }}</dt>
            <dd>
              <span>{{ t(reportState[report.state]) }}</span>
              <time :datetime="report.updated_at">{{ reportDate(report.updated_at) }}</time>
            </dd>
          </div>
        </dl>
      </UiDisclosure>
    </template>
    <template v-if="$slots.actions" #actions>
      <slot name="actions" />
    </template>
    <template v-if="$slots.menu" #menu>
      <slot name="menu" />
    </template>
    <template v-if="$slots.feedback" #feedback>
      <slot name="feedback" />
    </template>
  </UiTrackRow>
  <div v-else-if="entry.kind !== 'recording'" ref="row" :class="$style['catalog-row']">
    <span :class="$style.artwork" aria-hidden="true">
      <img v-if="artwork" :src="artwork" alt="" :class="$style.cover" @error="artwork = null">
      <Disc3 v-else-if="entry.kind === 'release'" :size="18" />
      <UserRound v-else :size="18" />
    </span>
    <div v-if="entry.kind === 'release'" :class="$style.details">
      <strong>{{ entry.release.title }}</strong>
      <span v-if="navigable" :class="$style.artists">
        <button v-for="artist in entry.release.artists" :key="artist.id" type="button" @click="emit('openArtist', artistDestination(artist))">{{ artist.name }}</button>
      </span>
      <span v-else>{{ entry.release.artists.map(artist => artist.name).join(', ') }}</span>
      <span>{{ entry.release.release_date ? `${entry.release.release_date} · ` : '' }}{{ t('catalogRelease') }}</span>
    </div>
    <div v-else :class="$style.details">
      <strong>{{ entry.artist.name }}</strong>
      <span>{{ t('catalogArtist') }}</span>
    </div>
    <slot name="actions" />
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.catalog-row {
  display: flex;
  align-items: center;
  gap: var(--space-md);
  padding: var(--space-sm);
}

.artwork {
  flex: none;
  display: grid;
  place-items: center;
  inline-size: 2.5rem;
  block-size: 2.5rem;
  border-radius: var(--radius-control);
  color: var(--color-accent);
  background: var(--color-selected);
}

.cover {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
  border-radius: inherit;
}

.details {
  flex: 1;
  display: grid;
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.details span, .duration {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.version {
  margin-inline-start: var(--space-xs);

  @include type.text-weight(regular);

  color: var(--color-text-secondary);
}

.artists {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.artist-link, .artists button {
  padding: 0;
  border: 0;
  color: inherit;

  @include type.text-inherit;
  @include type.text-underline;

  background: transparent;
  cursor: pointer;
}

.duration {
  @include type.text-tabular;
}

.reports {
  @include type.text-style(secondary);

  margin-block-start: var(--space-xs);
  color: var(--color-text-secondary);
}


.reports dl {
  display: grid;
  gap: var(--space-xs);
  margin-block: var(--space-xs) 0;
}

.reports dd {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs) var(--space-sm);
  margin: 0;
}
</style>
