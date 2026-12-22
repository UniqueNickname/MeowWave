<script setup lang="ts">
import type { AlbumEdition, AlbumState, ArtistCandidate, ArtistState, CatalogArtworkTarget } from '../../../shared/platform'
import { computed, nextTick, ref, watch } from 'vue'
import { catalogEditorNavigation } from '../model/useCatalogEditorNavigation'
import CatalogAlbumEditor from './CatalogAlbumEditor.vue'
import CatalogArtistEditor from './CatalogArtistEditor.vue'
import CatalogArtworkEditor from './CatalogArtworkEditor.vue'
import CatalogRecordingEditor from './CatalogRecordingEditor.vue'

const emit = defineEmits<{ artistChanged: [] }>()
const navigation = catalogEditorNavigation()!
const target = navigation.main
const nested = navigation.supportingArtist
const album = ref<InstanceType<typeof CatalogAlbumEditor>>()
const recording = ref<InstanceType<typeof CatalogRecordingEditor>>()
const parent = ref<HTMLElement>()
const artwork = ref<InstanceType<typeof CatalogArtworkEditor>>()
const artworkTarget = computed<CatalogArtworkTarget | undefined>(() => {
  if (nested.value) return undefined
  const editor = target.value
  if (editor?.kind === 'artist' && editor.id) return { kind: 'artist', id: editor.id }
  if (editor?.kind === 'album' && editor.target.id && !editor.target.newEdition)
    return { kind: 'release', id: editor.target.id }
  return undefined
})
watch(nested, async (active) => {
  if (active) return
  await nextTick()
  parent.value?.querySelector<HTMLElement>('h1')?.focus({ preventScroll: true })
})

function chooseArtist(candidate: Pick<ArtistCandidate, 'id' | 'name' | 'display_name'>) {
  const title = candidate.display_name || candidate.name
  if (nested.value) {
    album.value?.addArtist(candidate.id, title)
    recording.value?.addCredit(candidate.id, title)
    navigation.close()
  } else navigation.show({ kind: 'artist', id: candidate.id, title })
}

function artistSaved(state: ArtistState) {
  emit('artistChanged')
  if (target.value?.kind === 'artist' && target.value.id === state.id) navigation.finish(false)
  else chooseArtist({ id: state.id, name: state.entity.name, display_name: state.entity.display_name ?? null })
}

function albumSaved(state: AlbumState<AlbumEdition>) {
  navigation.show({ kind: 'release', id: state.id, title: state.entity.title, groupId: state.entity.group_id })
}
</script>

<template>
  <div v-show="!nested" ref="parent">
    <CatalogRecordingEditor
      v-if="target?.kind === 'recording'" :key="target.key" ref="recording" :target="target.target"
      @close="navigation.close" @saved="navigation.finish()" @create-artist="navigation.createCredit"
    />
    <CatalogAlbumEditor
      v-else-if="target?.kind === 'album'" :key="target.key" ref="album" :target="target.target"
      @close="navigation.close" @saved="albumSaved" @next-edition="navigation.edition" @create-artist="navigation.createCredit" @artwork="artwork?.show()"
    />
  </div>
  <CatalogArtistEditor
    v-if="nested || target?.kind === 'artist'" :key="nested ? 'credit' : target?.key"
    :artist-id="target?.kind === 'artist' ? target.id : undefined" :initial-name="!nested && target?.kind === 'artist' ? target.initialName : undefined" :artwork="Boolean(artworkTarget)"
    @close="navigation.close" @saved="artistSaved" @open-artist="chooseArtist" @artwork="artwork?.show()"
  />
  <CatalogArtworkEditor v-if="artworkTarget" ref="artwork" :key="artworkTarget.id" :target="artworkTarget" />
</template>
