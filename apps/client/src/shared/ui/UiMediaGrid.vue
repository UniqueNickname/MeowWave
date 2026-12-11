<script setup lang="ts">
defineProps<{ title: string; count: number }>()
</script>

<template>
  <section :class="$style.section" :aria-label="title">
    <h2 :class="$style.heading">
      {{ title }} <span :class="$style.count">{{ count }}</span>
    </h2>
    <div :class="$style.grid">
      <slot />
    </div>
  </section>
</template>

<style module lang="scss">
.section {
  min-inline-size: 0;
  margin-block: var(--space-lg);
}

.heading {
  margin: 0 0 var(--space-sm);
  font-size: 1.125rem;
}

.count {
  color: var(--color-text-secondary);
  font-weight: 400;
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 9.5rem), 1fr));
  gap: var(--space-md) var(--space-sm);
  align-items: start;
}
</style>
