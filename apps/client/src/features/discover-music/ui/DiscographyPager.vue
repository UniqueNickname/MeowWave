<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ChevronLeft, ChevronRight } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiIconButton } from '../../../shared/ui'
import { discographyPageLinks } from '../model/discographyView'

const props = defineProps<{ pages: number; start: number; end: number; total: number; more?: boolean; loading?: boolean }>()
defineEmits<{ more: [] }>()
const page = defineModel<number>({ required: true })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const links = computed(() => discographyPageLinks(page.value, props.pages))
</script>

<template>
  <div :class="$style.footer">
    <span role="status" :class="$style.count">{{ t('discographyRange', { start, end, total }) }}</span>
    <nav v-if="pages > 1" :class="$style.pages" :aria-label="t('discographyPages')">
      <UiIconButton compact :label="t('discographyPrevious')" :disabled="page === 1" @click="page--">
        <ChevronLeft :size="16" aria-hidden="true" />
      </UiIconButton>
      <template v-for="(item, index) in links" :key="index">
        <span v-if="item === 'gap'" aria-hidden="true">…</span>
        <UiButton
          v-else :variant="page === item ? 'primary' : 'ghost'" :aria-current="page === item ? 'page' : undefined"
          :aria-label="String(item)" :data-discography-page="item" @click="page = item"
        >
          {{ item }}
        </UiButton>
      </template>
      <UiIconButton compact :label="t('discographyNext')" :disabled="page === pages" @click="page++">
        <ChevronRight :size="16" aria-hidden="true" />
      </UiIconButton>
    </nav>
    <UiButton v-if="more" id="discography-more" variant="ghost" :disabled="loading" @click="$emit('more')">
      {{ t('discographyLoadMore') }}
    </UiButton>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.footer {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  gap: var(--space-sm);
  align-items: center;
  margin-block-start: var(--space-sm);
  padding-block-start: var(--space-xs);
  border-block-start: var(--panel-divider-width) solid var(--color-panel-border);
}

.count {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.pages {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-xs);
}

.pages button {
  min-block-size: var(--control-size-compact);
  min-inline-size: var(--control-size-compact);
  padding: var(--space-xs);
  border-radius: var(--radius-pill);
}
</style>
