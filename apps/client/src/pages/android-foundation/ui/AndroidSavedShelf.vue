<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidCollectionKind } from '../../../shared/platform'
import { ChevronRight } from '@lucide/vue'
import { computed, onMounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'
import { useMobilePage } from '../model/useMobilePage'
import AndroidMobileCover from './AndroidMobileCover.vue'

const props = defineProps<{ kind: AndroidCollectionKind, home: boolean, showEmpty: boolean }>()
defineEmits<{ open: [id: string, title: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
interface Card { id: string, title: string, subtitle: string }
const type = computed(() => props.kind === 'save_album' ? 'release' : 'artist')
const label = computed(() => t(props.kind === 'save_album' ? 'androidMobile.savedAlbums' : 'androidMobile.followedArtists'))
const { rows, next, busy, error, sentinel, load } = useMobilePage<Card>(async cursor => {
  const offset = Number(cursor ?? 0)
  const page = await androidAccount.collectionPage(props.kind,offset,20)
  const items = page.items.flatMap(row => {
    const meta = row.metadata
    if (!meta || typeof meta.id !== 'string') return []
    const title = props.kind === 'save_album' ? meta.title : meta.name
    if (typeof title !== 'string') return []
    const subtitle = props.kind === 'save_album' && Array.isArray(meta.artists) ? meta.artists.map(person => person.name).filter(Boolean).join(', ') : t('androidMobile.artist')
    return [{ id: meta.id, title, subtitle }]
  })
  return { items, has_more: page.next_offset !== null, next_cursor: page.next_offset === null ? null : String(page.next_offset) }
}, row => row.id)
onMounted(() => { void load(true) })
</script>

<template>
  <section v-if="showEmpty || rows.length || busy || error" :class="[$style.shelf,{[$style.home]:home}]">
    <h2 v-if="home || showEmpty">
      {{ label }}
    </h2>
    <p v-if="error" role="alert">
      {{ t('androidMobile.error') }} <UiButton @click="load(true)">
        {{ t('authRetry') }}
      </UiButton>
    </p>
    <p v-else-if="busy && !rows.length" role="status">
      {{ t('androidMobile.loading') }}
    </p>
    <p v-else-if="!rows.length">
      {{ t('androidMobile.noResults') }}
    </p>
    <div :class="$style.list">
      <button v-for="row in rows" :key="row.id" type="button" :class="$style.row" @click="$emit('open',row.id,row.title)">
        <span :class="$style.cover"><AndroidMobileCover :id="row.id" :kind="type" /></span>
        <span :class="$style.text"><strong>{{ row.title }}</strong><span>{{ row.subtitle }}</span></span>
        <ChevronRight v-if="!home" :class="$style.chevron" :size="20" />
      </button>
      <div v-if="next !== null" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
    </div>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.shelf {
  display: grid;
  gap: 0;
}

.shelf h2 {
  margin: 0;

  @include type.text-heading(section);
}

.list {
  display: grid;
  gap: 0;
}

.row {
  display: flex;
  align-items: center;
  gap: 0;
  padding: 6px 0;
  border: 0;
  background: transparent;
  color: inherit;
  min-inline-size: 0;
  min-block-size: 62px;

  @include type.text-inherit; @include type.text-align-start;
}

.cover {
  flex: 0 0 48px;

  --mobile-cover-radius: 10px;
}

.text {
  display: grid;
  min-inline-size: 0;
  flex: 1;
  gap: 2px;
}

.text strong {
  @include type.text-style(action);
  @include type.text-weight(bold);
}

.chevron {
  color: var(--color-text-secondary);
  flex: none;
  margin-inline-end: 8px;
}

.text strong, .text span {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.text strong {
  @include type.text-style(action);
  @include type.text-weight(bold);
}

.chevron {
  color: var(--color-text-secondary);
  flex: none;
  margin-inline-end: 8px;
}

.text span {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.home .list {
  display: flex;
  gap: 0;
  overflow-x: auto;
  margin-inline-end: -16px;
  padding-inline-end: 16px;
}

.home .row {
  flex: 0 0 150px;
  display: grid;
  align-content: start;
  gap: 6px;
  padding: 0;
}

.home .cover {
  --mobile-cover-radius: 16px;

  inline-size: 150px;
}

.sentinel {
  block-size: 1px;
  inline-size: 1px;
  flex: none;
}

.row > * + * {
  margin-inline-start: 14px;
}

.home .list > * + * {
  margin-inline-start: 14px;
}

.home .row > * + * {
  margin-inline-start: 0;
}
</style>
