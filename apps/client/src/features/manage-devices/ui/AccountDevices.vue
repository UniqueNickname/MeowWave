<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type {AccountDevice} from '../../../shared/platform';
import { Laptop, Smartphone } from '@lucide/vue'
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { readAccountDevices, requiresProfileRefresh, revokeAccountDevice } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'
import PairDeviceDialog from './PairDeviceDialog.vue'

const props = defineProps<{ serverUrl: string; desktopAuthorized?: boolean }>()
const emit = defineEmits<{ expired: [] }>()
const pairingOpen = ref(false)
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const devices = ref<AccountDevice[]>([])
const currentId = ref('')
const cursor = ref<string | null>(null)
const revoked = ref(new Set<string>())
const loading = ref(false)
const revoking = ref<string>()
const loadFailed = ref(false)
const revokeError = ref<keyof Messages>()
const dateFormat = computed(() => new Intl.DateTimeFormat(locale.value, {
  dateStyle: 'medium',
  timeStyle: 'short',
}))

async function loadDevices() {
  if (loading.value || revoking.value) return
  loading.value = true
  loadFailed.value = false
  try {
    const page = await readAccountDevices(cursor.value)
    devices.value.push(...page.items)
    cursor.value = page.next_cursor
    currentId.value = page.current_device_id
  } catch (error) {
    if (requiresProfileRefresh(error)) emit('expired')
    else loadFailed.value = true
  } finally {
    loading.value = false
  }
}

async function revokeDevice(id: string) {
  if (loading.value || revoking.value) return
  revoking.value = id
  revokeError.value = undefined
  try {
    await revokeAccountDevice(id)
    revoked.value.add(id)
  } catch (error) {
    if (requiresProfileRefresh(error)) emit('expired')
    else revokeError.value = error === 'DEVICE_NOT_FOUND' ? 'deviceNotFound' : 'deviceRevokeFailed'
  } finally {
    revoking.value = undefined
  }
}

function lastSeen(value: string) {
  const timestamp = Date.parse(value)
  return Number.isFinite(timestamp) ? dateFormat.value.format(timestamp) : value
}

function paired() {
  devices.value = []
  cursor.value = null
  revoked.value.clear()
  void loadDevices()
}

onMounted(loadDevices)
</script>

<template>
  <section :class="$style.devices" aria-labelledby="devices-heading" :aria-busy="loading || !!revoking">
    <div :class="$style.heading">
      <h3 id="devices-heading">
        {{ t('deviceHeading') }}
      </h3>
      <UiButton v-if="props.desktopAuthorized === true" id="device-add" variant="ghost" :disabled="loading || !!revoking" @click="pairingOpen = true">
        <Smartphone :size="16" aria-hidden="true" /> {{ t('devicePairTitle') }}
      </UiButton>
    </div>
    <PairDeviceDialog v-if="pairingOpen" :server-url="props.serverUrl" @close="pairingOpen = false" @paired="paired" @expired="emit('expired')" />
    <ul v-if="devices.length">
      <li v-for="device in devices" :key="device.id">
        <div :class="$style['device-row']">
          <component :is="device.platform === 'android' ? Smartphone : Laptop" :size="18" aria-hidden="true" />
          <div :class="$style['device-details']">
            <strong>{{ device.name }}</strong>
            <span v-if="device.revoked_at || revoked.has(device.id)" :class="$style.muted">{{ t('deviceRevoked') }}</span>
            <span v-else-if="device.id === currentId" :class="$style.current">{{ t('deviceCurrent') }}</span>
            <time v-else :class="$style.muted" :datetime="device.last_seen_at">{{ lastSeen(device.last_seen_at) }}</time>
          </div>
        </div>
        <UiButton
          v-if="!device.revoked_at && !revoked.has(device.id) && device.id !== currentId"
          :class="$style['device-action']"
          variant="ghost"
          :disabled="loading || !!revoking"
          :aria-label="t('deviceRevokeNamed', { name: device.name })"
          @click="revokeDevice(device.id)"
        >
          {{ t(revoking === device.id ? 'deviceRevoking' : 'deviceRevoke') }}
        </UiButton>
      </li>
    </ul>
    <p v-else-if="!loading && !loadFailed" :class="$style.muted">
      {{ t('deviceEmpty') }}
    </p>
    <p v-if="loading" role="status" :class="$style.muted">
      {{ t('deviceLoading') }}
    </p>
    <p v-if="revokeError" role="alert" :class="$style.error">
      {{ t(revokeError) }}
    </p>
    <p v-if="loadFailed" role="alert" :class="$style.error">
      {{ t('deviceLoadFailed') }}
    </p>
    <UiButton
      v-if="cursor || loadFailed"
      variant="ghost"
      :class="$style['device-action']"
      :disabled="loading || !!revoking"
      @click="loadDevices"
    >
      {{ t(loadFailed ? 'authRetry' : 'deviceMore') }}
    </UiButton>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.devices {
  margin-block: var(--space-md);
  padding-block-start: var(--space-md);
  border-block-start: 1px solid var(--color-panel-border);
}

.heading {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-xs);
  flex-wrap: wrap;
}

:where(.devices) h3 {
  margin: 0 0 var(--space-sm);

  @include type.text-style(body);
}

:where(.devices) ul {
  display: grid;
  gap: var(--space-xs);
  margin: 0;
  padding: 0;
  list-style: none;
}

:where(.devices) li {
  padding: var(--space-sm);
  border-radius: var(--radius-control);
  background: var(--color-elevated);
}

.device-row {
  display: flex;
  align-items: flex-start;
  gap: var(--space-sm);
}

.device-row > svg {
  flex: none;
  color: var(--color-accent);
  margin-block-start: 0.1rem;
}

.device-details {
  display: grid;
  min-inline-size: 0;
  overflow-wrap: anywhere;

  @include type.text-style(secondary);
}

.muted {
  color: var(--color-text-secondary);
}

.current {
  color: var(--color-accent);
}

.error {
  color: var(--color-error);
}

.device-action {
  padding-inline: var(--space-xs);

  @include type.text-style(secondary);
}

.devices p {
  margin-block: var(--space-sm);

  @include type.text-style(secondary);
}
</style>
