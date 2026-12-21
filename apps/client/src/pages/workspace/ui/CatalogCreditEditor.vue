<script setup lang="ts" generic="Credit extends { artist_id: string }">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ArrowDown, ArrowUp, Trash2 } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiIconButton } from '../../../shared/ui'
import AlbumCatalogPicker from './AlbumCatalogPicker.vue'
import CatalogCreditArtist from './CatalogCreditArtist.vue'

const props = defineProps<{ headingId: string; disabled: boolean; artistName: (credit: Credit) => string }>()
defineEmits<{ select: [id: string, title: string]; createArtist: [] }>()
defineSlots<{ fields: (props: { credit: Credit; index: number }) => unknown }>()
const credits = defineModel<Credit[]>('credits', { required: true })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

function move(index: number, step: -1 | 1) {
  const other = index + step
  if (props.disabled || other < 0 || other >= credits.value.length) return
  const reordered = [...credits.value]
  const [credit] = reordered.splice(index, 1)
  if (!credit) return
  reordered.splice(other, 0, credit)
  credits.value = reordered
}
</script>

<template>
  <section :class="$style.panel" :aria-labelledby="headingId">
    <h2 :id="headingId">
      {{ t('albumEditor.artists', { count: credits.length }) }}
    </h2>
    <ul v-if="credits.length" :class="$style.credits">
      <li v-for="(credit, i) in credits" :key="credit.artist_id" :class="$style.credit">
        <CatalogCreditArtist :id="credit.artist_id" :name="artistName(credit) || credit.artist_id" />
        <slot name="fields" :credit="credit" :index="i" />
        <div :class="$style.controls">
          <UiIconButton compact :label="t('recordingEditor.moveCreditUp', { n: i + 1 })" :disabled="disabled || i === 0" @click="move(i, -1)">
            <ArrowUp :size="16" aria-hidden="true" />
          </UiIconButton>
          <UiIconButton compact :label="t('recordingEditor.moveCreditDown', { n: i + 1 })" :disabled="disabled || i === credits.length - 1" @click="move(i, 1)">
            <ArrowDown :size="16" aria-hidden="true" />
          </UiIconButton>
          <UiIconButton compact :label="t('albumEditor.removeArtist', { title: artistName(credit) || credit.artist_id })" :disabled="disabled" @click="credits = credits.filter(item => item.artist_id !== credit.artist_id)">
            <Trash2 :size="16" aria-hidden="true" />
          </UiIconButton>
        </div>
      </li>
    </ul>
    <AlbumCatalogPicker kind="artist" :disabled="disabled || credits.length >= 50" @select="(id, name) => $emit('select', id, name)" />
    <UiButton type="button" variant="ghost" :disabled="disabled || credits.length >= 50" @click="$emit('createArtist')">
      {{ t('artistEditor.create') }}
    </UiButton>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: grid;
  align-content: start;
  min-inline-size: 0;
  gap: var(--space-sm);
  padding: var(--space-md);
  background: var(--color-surface);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
}

.panel h2 {
  margin: 0;

  @include type.text-heading(section);
}

.credits {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 8.125rem), 1fr));
  gap: var(--space-sm);
  margin: 0;
  padding: 0;
  list-style: none;
}

.credit {
  display: grid;
  grid-template-rows: auto 1fr;
  align-content: start;
  min-inline-size: 0;
  gap: var(--space-xs);
  padding: var(--space-xs);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  overflow-wrap: anywhere;
}

.controls {
  display: flex;
  align-items: center;
  justify-content: center;
  flex-wrap: wrap;
  gap: var(--space-xs);
}
</style>
