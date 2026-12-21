<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

interface Edition {
  id: string
  title: string
  subtitle?: string
  artwork?: string
  hidden: boolean
}

const props = defineProps<{
  editions: Edition[]
  pendingId?: string
  status?: string
  problem?: boolean
}>()
defineEmits<{ change: [edition: Edition, hidden: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const visible = computed(() => props.editions.filter(edition => !edition.hidden))
const hidden = computed(() => props.editions.filter(edition => edition.hidden))
const feedback = ref<HTMLElement>()
watch(() => props.status, status => {
  if (status) feedback.value?.focus()
}, { flush: 'post' })
</script>

<template>
  <section v-if="editions.length" :aria-label="t('releaseVisibilityManage')" :class="$style.panel">
    <p :class="$style.muted">
      {{ t('releaseVisibilityPersonal') }}
    </p>
    <p ref="feedback" role="status" tabindex="-1" :class="$style.status">
      {{ status }}
    </p>
    <p v-if="problem" role="alert" :class="$style.status">
      {{ t('releaseVisibilityFailed') }}
    </p>
    <details v-for="group in [visible, hidden]" :key="group === visible ? 'visible' : 'hidden'" :open="group === visible || undefined">
      <summary>
        {{ group === visible ? t('releaseVisibilityVisible', { count: group.length }) : t('releaseVisibilityHidden', { count: group.length }) }}
      </summary>
      <ul v-if="group.length" :class="$style.editions">
        <li v-for="edition in group" :key="edition.id" :class="$style.edition">
          <img v-if="edition.artwork" :class="$style.artwork" :src="edition.artwork" alt="" loading="lazy">
          <div :class="$style.description">
            <strong>{{ edition.title }}</strong>
            <span v-if="edition.subtitle" :class="$style.muted">{{ edition.subtitle }}</span>
          </div>
          <UiButton
            variant="ghost" :disabled="Boolean(pendingId)" :aria-busy="pendingId === edition.id"
            :aria-label="t(edition.hidden ? 'releaseVisibilityRestoreTitle' : 'releaseVisibilityHideTitle', { title: edition.title })"
            @click="$emit('change', edition, !edition.hidden)"
          >
            {{ t(edition.hidden ? 'releaseVisibilityRestore' : 'releaseVisibilityHide') }}
          </UiButton>
        </li>
      </ul>
    </details>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: grid;
  gap: var(--space-md);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  padding: var(--space-md);
}

.panel p {
  margin: 0;
}

.panel summary {
  padding: var(--space-sm) 0;
  cursor: pointer;

  @include type.text-weight(semibold);
}

.muted {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.status:empty {
  display: none;
}

.editions {
  display: grid;
  gap: var(--space-sm);
  margin: 0;
  padding: 0;
  list-style: none;
}

.edition {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
  padding-block: var(--space-sm);
  border-block-start: var(--border-width) solid var(--color-border);
}

.description {
  display: grid;
  flex: 1 1 12rem;
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.artwork {
  inline-size: var(--control-size);
  block-size: var(--control-size);
  border-radius: var(--radius-control);
  object-fit: cover;
}
</style>
