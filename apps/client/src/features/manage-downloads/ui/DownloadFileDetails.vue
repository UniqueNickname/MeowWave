<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem } from '../../../shared/platform'
import { Copy } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { notify, UiDisclosure, UiIconButton } from '../../../shared/ui'
import { publicSourceAddress } from '../model/publicSourceAddress'

const props = defineProps<{ item: DownloadItem }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const details = computed(() => props.item.file_details)
const format = computed(() => new Intl.NumberFormat(locale.value, { maximumFractionDigits: 1 }))
const sourceUrl = computed(() => publicSourceAddress(details.value?.origin))
const provider = computed(() => details.value?.origin?.provider ?? details.value?.legacy_provider)

async function copy() {
  if (!sourceUrl.value) return
  try {
    await navigator.clipboard.writeText(sourceUrl.value)
    notify.success(t('fileSource.copied'))
  } catch {
    notify.error(t('fileSource.copyFailed'))
  }
}
</script>

<template>
  <UiDisclosure :label="t('fileSource.title')">
    <dl :class="$style.details">
      <div>
        <dt>{{ t('fileSource.original') }}</dt>
        <dd>
          {{ details?.declared_import_origin ?? (provider ? t(`sources.names.${provider}`) : (details?.local_file || details?.delivery === 'local_import') ? t('localAudioReview.local') : t('fileSource.unknown')) }}
          <span v-if="details?.declared_import_origin">{{ t('fileSource.declared') }}</span>
          <span v-if="details?.origin?.confidence === 'client_reported'">{{ t('fileSource.reported') }}</span>
        </dd>
      </div>
      <div>
        <dt>{{ t('fileSource.receivedVia') }}</dt>
        <dd>{{ details?.delivery ? t(`fileSource.delivery.${details.delivery}`) : t('fileSource.unknown') }}</dd>
      </div>
      <div v-if="details?.origin">
        <dt>{{ t('fileSource.methodLabel') }}</dt>
        <dd>{{ t(`fileSource.method.${details.origin.method}`) }}</dd>
      </div>
      <template v-if="details?.audio">
        <div>
          <dt>{{ t('fileSource.format') }}</dt>
          <dd>
            {{ details.audio.container.toUpperCase() }}
            <template v-if="details.audio.codec !== details.audio.container">
              · {{ details.audio.codec.toUpperCase() }}
            </template>
          </dd>
        </div>
        <div v-if="details.audio.bitrate">
          <dt>{{ t('fileSource.bitrate') }}</dt>
          <dd>{{ t('fileSource.kbps', { value: format.format(details.audio.bitrate / 1000) }) }}</dd>
        </div>
        <div v-if="details.audio.sample_rate">
          <dt>{{ t('fileSource.sampleRate') }}</dt>
          <dd>{{ t('fileSource.khz', { value: format.format(details.audio.sample_rate / 1000) }) }}</dd>
        </div>
      </template>
    </dl>
    <p v-if="!details?.audio" :class="$style.note">
      {{ t('fileSource.noMeasurements') }}
    </p>
    <div v-if="sourceUrl" :class="$style.link">
      <label for="download-source-url">{{ t('fileSource.address') }}</label>
      <div>
        <input id="download-source-url" type="text" :value="sourceUrl" readonly @focus="($event.target as HTMLInputElement).select()">
        <UiIconButton :label="t('fileSource.copy')" compact @click="copy">
          <Copy :size="16" aria-hidden="true" />
        </UiIconButton>
      </div>
    </div>
  </UiDisclosure>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.details {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 9rem), 1fr));
  gap: var(--space-sm);
  margin: 0;
}

.details dt,
.details span,
.note,
.link label {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.details dd,
.note {
  margin: 0;
  overflow-wrap: anywhere;
}

.details span {
  display: block;
}

.link {
  display: grid;
  gap: var(--space-xs);
}

.link div {
  display: flex;
  gap: var(--space-xs);
}

.link input {
  min-inline-size: 0;
  flex: 1;
  padding-inline: var(--space-sm);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);
}
</style>
