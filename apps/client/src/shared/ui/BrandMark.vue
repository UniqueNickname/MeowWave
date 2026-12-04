<template><span :class="$style.mark" aria-hidden="true" /></template>

<style module lang="scss">
.mark {
  display: inline-block;
  inline-size: 1.35em;
  block-size: 1em;
  background: var(--color-accent);
  mask: url('./meowwave-mark.png') center / contain no-repeat;
}
</style>
