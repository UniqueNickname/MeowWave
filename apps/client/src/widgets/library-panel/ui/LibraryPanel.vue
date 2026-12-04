<script setup lang="ts">
import { Disc3, ListMusic, PanelLeftClose, PanelLeftOpen } from '@lucide/vue'
import { nextTick, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import type { AppLocale, Messages } from '../../../shared/i18n'
import { UiButton } from '../../../shared/ui'

const categories = [
  { id: 'playlists', title: 'libraryPlaylists', empty: 'libraryNoPlaylists', icon: ListMusic },
  { id: 'albums', title: 'libraryAlbums', empty: 'libraryNoAlbums', icon: Disc3 },
] as const
type Category = typeof categories[number]['id']
const compact = defineModel<boolean>({ required: true })
const selected = ref<Category | 'all'>('all')
const content = ref<HTMLElement>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

async function openCategory(category: Category) {
  selected.value = category
  compact.value = false
  await nextTick()
  content.value?.querySelector<HTMLElement>('#library-' + category)?.focus()
}
</script>

<template>
  <aside id="media-library" class="library" :class="{ compact }" aria-labelledby="library-title">
    <header>
      <h2 id="library-title" :class="{ 'screen-reader': compact }">{{ t('library') }}</h2>
      <UiButton id="toggle-media-library" class="icon-button" variant="ghost"
        :aria-expanded="!compact" aria-controls="library-content"
        :aria-label="t(compact ? 'libraryExpand' : 'libraryCollapse')"
        :title="t(compact ? 'libraryExpand' : 'libraryCollapse')"
        @click="compact = !compact">
        <PanelLeftOpen v-if="compact" :size="19" aria-hidden="true" />
        <PanelLeftClose v-else :size="19" aria-hidden="true" />
      </UiButton>
    </header>
    <div v-if="compact" class="rail" role="group" :aria-label="t('libraryCategories')">
      <UiButton v-for="category in categories" :key="category.id" class="icon-button" variant="ghost"
        :aria-label="t(category.title)" :title="t(category.title)" @click="openCategory(category.id)">
        <component :is="category.icon" :size="19" aria-hidden="true" />
      </UiButton>
    </div>
    <div id="library-content" ref="content" :hidden="compact">
      <template v-if="!compact">
        <div class="filters" role="group" :aria-label="t('libraryCategories')">
          <UiButton variant="ghost" :aria-pressed="selected === 'all'" @click="selected = 'all'">{{ t('libraryAll') }}</UiButton>
          <UiButton v-for="category in categories" :key="category.id" variant="ghost"
            :aria-pressed="selected === category.id" @click="selected = category.id">{{ t(category.title) }}</UiButton>
        </div>
        <template v-for="category in categories" :key="category.id">
          <section v-if="selected === 'all' || selected === category.id" :aria-labelledby="'library-' + category.id">
            <h3 :id="'library-' + category.id" tabindex="-1">
              <component :is="category.icon" :size="17" aria-hidden="true" /> {{ t(category.title) }}
            </h3>
            <p>{{ t(category.empty) }}</p>
          </section>
        </template>
      </template>
    </div>
  </aside>
</template>

<style scoped>
.library {
  min-inline-size: 0;
  overflow: auto;
  padding: var(--space-sm);
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
}
header, h3 { display: flex; align-items: center; gap: var(--space-sm); }
header { justify-content: space-between; padding-inline-start: var(--space-xs); }
h2 { font-size: 1rem; margin: 0; }
.screen-reader { position: absolute; inline-size: 1px; block-size: 1px; overflow: hidden; clip-path: inset(50%); }
.icon-button { padding: 0; inline-size: 2.5rem; min-block-size: 2.5rem; flex: none; }
.compact header { justify-content: center; padding: 0; }
.rail { display: grid; justify-items: center; gap: var(--space-xs); margin-block-start: var(--space-sm); }
.rail button { background: var(--color-field); }
.filters { display: flex; flex-wrap: wrap; gap: var(--space-xs); margin-block: var(--space-sm); }
.filters button { padding: var(--space-xs) var(--space-sm); min-block-size: 2rem; font-size: 0.8rem; }
.filters [aria-pressed='true'] { background: var(--color-selected); }
section { padding: var(--space-sm) var(--space-xs); border-block-start: 1px solid var(--color-panel-border); }
h3, p { margin: 0; font-size: 0.875rem; }
h3 svg { color: var(--color-accent); }
p { margin-block-start: var(--space-xs); color: var(--color-text-secondary); }
@media (max-width: 46rem) {
  .compact { display: flex; align-items: center; gap: var(--space-sm); }
  .rail { display: flex; margin-block-start: 0; }
}
</style>
