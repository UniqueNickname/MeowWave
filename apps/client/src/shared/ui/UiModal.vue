<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'

const props = withDefaults(defineProps<{
  dismissible?: boolean
  blur?: boolean
}>(), { dismissible: true, blur: false })
const emit = defineEmits<{ close: [] }>()
const dialog = ref<HTMLDialogElement>()

onMounted(() => {
  if (dialog.value?.showModal) dialog.value.showModal()
  else dialog.value?.setAttribute('open', '')
})

onBeforeUnmount(() => {
  if (dialog.value?.open) dialog.value.close?.()
})

function dismiss() {
  if (props.dismissible) emit('close')
}

function outside(event: MouseEvent) {
  if (event.target !== dialog.value) return
  const bounds = dialog.value.getBoundingClientRect()
  if (event.clientX < bounds.left || event.clientX > bounds.right || event.clientY < bounds.top || event.clientY > bounds.bottom) dismiss()
}
</script>

<template>
  <dialog ref="dialog" :class="[$style.dialog, { [$style.blur]: blur }]" @cancel.prevent="dismiss" @click="outside">
    <slot />
  </dialog>
</template>

<style module lang="scss">
.dialog {
  inline-size: min(28rem, calc(100% - 2rem));
  max-block-size: calc(100% - 2rem);
  overflow: auto;
  padding: var(--space-lg);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-elevated);
  color: var(--color-text-primary);
  box-shadow: var(--panel-shadow);
}

.dialog::backdrop {
  background: rgb(0 0 0 / 35%);
}

.blur::backdrop {
  backdrop-filter: blur(8px);
  background: rgb(0 0 0 / 45%);
}
</style>
