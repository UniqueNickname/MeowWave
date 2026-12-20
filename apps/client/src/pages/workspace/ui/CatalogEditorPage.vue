<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ArrowLeft, Disc3, UserRound } from '@lucide/vue'
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

defineProps<{ kind: 'artist' | 'album'; title: string; busy: boolean }>()
defineEmits<{ close: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const titleRef = ref<HTMLElement>()
onMounted(() => titleRef.value?.focus({ preventScroll: true }))
</script>

<template>
  <article :class="$style.page" :aria-labelledby="`catalog-${kind}-heading`">
    <header :class="$style.heading">
      <UiButton variant="ghost" :disabled="busy" @click="$emit('close')">
        <ArrowLeft :size="18" aria-hidden="true" /> {{ t('back') }}
      </UiButton>
      <div :class="$style.hero">
        <span :class="$style.mark"><component :is="kind === 'album' ? Disc3 : UserRound" :size="25" aria-hidden="true" /></span>
        <div>
          <h1 :id="`catalog-${kind}-heading`" ref="titleRef" tabindex="-1">
            {{ title }}
          </h1>
          <p>{{ t(kind === 'album' ? 'albumEditor.pageDescription' : 'artistEditor.pageDescription') }}</p>
        </div>
      </div>
    </header>
    <div :class="$style.panel">
      <slot />
    </div>
  </article>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.page, .heading {
  display: grid;
  gap: var(--space-md);
  min-inline-size: 0;
}

.page {
  inline-size: min(100%, 56rem);
  margin-inline: auto;
  padding: var(--space-md);
  box-sizing: border-box;
}

.heading > button {
  justify-self: start;
}

.hero {
  display: flex;
  align-items: center;
  gap: var(--space-md);
  padding-block: var(--space-sm);
}

.mark {
  flex: 0 0 var(--control-size);
  min-block-size: var(--control-size);
  display: grid;
  place-items: center;
  color: var(--color-on-accent);
  background: var(--color-accent);
  border-radius: var(--radius-control);
}

.heading h1 {
  margin: 0;
  overflow-wrap: anywhere;

  @include type.text-heading(workspace-title);
}

.heading p {
  margin: 0;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.panel {
  padding: var(--space-md);
  background: var(--color-surface);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
}
</style>
