<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AudioReviewEdit } from '../../../shared/platform'
import type { AlbumReviewGroup } from '../model/localAudioAlbumReview'
import { onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure } from '../../../shared/ui'
import { applyAudioAlbum } from '../model/localAudioAlbumReview'

const props = defineProps<{ groups: AlbumReviewGroup[]; edit: (change: AudioReviewEdit) => Promise<boolean>; disabled?: boolean }>()
const emit = defineEmits<{ busy: [value: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const running = ref(false)
const done = ref(0)
const total = ref(0)
const issue = ref(false)
let controller: AbortController | undefined
async function choose(group: AlbumReviewGroup) {
  if (props.disabled || running.value) return
  controller = new AbortController()
  running.value = true
  emit('busy', true)
  done.value = 0
  total.value = group.rows.length
  issue.value = false
  try {
    await applyAudioAlbum(group, props.edit, controller.signal, count => { done.value = count })
  } catch {
    issue.value = !controller.signal.aborted
  } finally {
    controller = undefined
    running.value = false
    emit('busy', false)
  }
}
onScopeDispose(() => controller?.abort())
</script>

<template>
  <UiDisclosure v-if="groups.length || running || total" compact open :label="t('localAudioReview.album.heading')">
    <p :class="$style.note">
      {{ t('localAudioReview.album.hint') }}
    </p>
    <p v-if="total" role="status" :class="$style.note">
      {{ t('localAudioReview.album.progress', { count: done, total }) }}
    </p>
    <p v-if="issue" role="alert" :class="$style.note">
      {{ t('localAudioReview.album.error') }}
    </p>
    <UiButton v-if="running" variant="ghost" type="button" @click="controller?.abort()">
      {{ t('localAudioReview.album.stop') }}
    </UiButton>
    <ul v-else-if="groups.length" :class="$style.releases">
      <li v-for="group in groups" :key="group.edition.id" :class="$style.release">
        <div :class="$style.caption">
          <strong>{{ group.edition.title }}</strong>
          <span>{{ [group.edition.artist, group.edition.year, group.provider && t(`sources.names.${group.provider}`)].filter(Boolean).join(' · ') }}</span>
        </div>
        <UiButton type="button" variant="soft" :disabled="disabled" @click="choose(group)">
          {{ t('localAudioReview.album.choose', { count: group.rows.length }) }}
        </UiButton>
      </li>
    </ul>
  </UiDisclosure>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.note, .caption span {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.releases, .caption {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.releases {
  margin: 0;
  padding: 0;
  list-style: none;
}

.release {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--space-sm);
  padding-block: var(--space-xs);
  border-block-start: var(--border-width) solid var(--color-border);
  overflow-wrap: anywhere;
}
</style>
