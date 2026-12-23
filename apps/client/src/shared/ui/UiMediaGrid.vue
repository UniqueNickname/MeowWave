<script setup lang="ts">
defineProps<{ title: string; count?: number }>()
</script>

<template>
  <section :class="$style.section" :aria-label="title">
    <h2 :class="$style.heading">
      {{ title }} <span v-if="count !== undefined" :class="$style.count">{{ count }}</span>
    </h2>
    <div :class="$style.grid">
      <slot />
    </div>
  </section>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.section {
  min-inline-size: 0;
  margin-block: var(--space-lg);
}

.heading {
  margin: 0 0 var(--space-sm);

  @include type.text-style(section);
}

.count {
  color: var(--color-text-secondary);

  @include type.text-weight(regular);
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, var(--media-card-width)), var(--ag-card-max-width, 1fr)));
  gap: var(--space-md) var(--media-card-gap);
  align-items: start;
}
</style>
