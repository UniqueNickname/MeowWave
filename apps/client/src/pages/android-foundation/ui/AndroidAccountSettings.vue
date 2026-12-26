<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDevice } from '../../../shared/platform'
import { Monitor, Smartphone } from '@lucide/vue'
import { onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount } from '../../../shared/platform'
import { UiButton, UiDisclosure, UiField } from '../../../shared/ui'
import { accountError } from '../model/useAndroidAccount'

const props = defineProps<{
  serverUrl: string
  deviceId: string
  busy: boolean
  changeServer: (url: string, password: string) => Promise<void>
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const address = ref(props.serverUrl)
const addressOpen = ref(false)
const devicesOpen = ref(true)
const password = ref('')
const deviceBusy = ref(false)
const devices = ref<AndroidDevice[]>()
const cursor = ref<string | null>(null)
const confirmId = ref<string>()
const failure = ref('')
watch(() => props.serverUrl, (url) => {
  address.value = url
  addressOpen.value = false
  devices.value = undefined
  cursor.value = null
  confirmId.value = undefined
  devicesOpen.value = true
  void loadDevices()
})
onMounted(() => { void loadDevices() })

function toggleSection(section: 'address' | 'devices', event: Event) {
  if (!(event.target instanceof HTMLDetailsElement)) return
  const open = event.target.open
  if (section === 'address') {
    addressOpen.value = open
    if (open) devicesOpen.value = false
  } else {
    devicesOpen.value = open
    if (open) {
      addressOpen.value = false
      if (!devices.value) void loadDevices()
    }
  }
}

async function changeAddress() {
  try {
    await props.changeServer(address.value.trim(), password.value)
  } finally {
    password.value = ''
  }
}

async function loadDevices(more = false) {
  if (deviceBusy.value) return
  deviceBusy.value = true
  failure.value = ''
  const server = props.serverUrl
  try {
    const page = await androidAccount.devices(more ? cursor.value : null)
    if (server !== props.serverUrl) return
    const previous = more ? devices.value ?? [] : []
    devices.value = [...previous, ...page.items.filter(item => !previous.some(old => old.id === item.id))]
    cursor.value = page.next_cursor
  } catch (reason) {
    if (server === props.serverUrl) {
      failure.value = accountError(typeof reason === 'string' ? reason : reason instanceof Error ? reason.message : null) || 'deviceLoadFailed'
    }
  } finally {
    deviceBusy.value = false
    if (server !== props.serverUrl && devicesOpen.value) void loadDevices()
  }
}

async function revoke(id: string) {
  if (confirmId.value !== id || deviceBusy.value) return
  deviceBusy.value = true
  failure.value = ''
  try {
    await androidAccount.revokeDevice(id)
    confirmId.value = undefined
    // Re-read the authoritative server list; don't invent a successful status.
    deviceBusy.value = false
    await loadDevices()
  } catch (reason) {
    failure.value = accountError(typeof reason === 'string' ? reason : reason instanceof Error ? reason.message : null) || 'deviceRevokeFailed'
  } finally {
    deviceBusy.value = false
  }
}
</script>

<template>
  <UiDisclosure :class="$style.card" :label="t('androidAccount.changeServer')" :open="addressOpen" @toggle="toggleSection('address', $event)">
    <p :class="$style.hint">
      {{ t('androidAccount.changeServerHint') }}
    </p>
    <form :class="$style.form" @submit.prevent="changeAddress">
      <UiField id="android-new-address" v-model="address" type="url" :label="t('authServer')" :max-length="512" :disabled="busy" required />
      <UiField id="android-address-password" v-model="password" type="password" :label="t('authPassword')" autocomplete="current-password" :disabled="busy" :max-length="128" required />
      <UiButton type="submit" :disabled="busy || address.trim() === serverUrl">
        {{ t('androidAccount.changeServer') }}
      </UiButton>
    </form>
  </UiDisclosure>
  <UiDisclosure :class="$style.card" :label="t('deviceHeading')" :open="devicesOpen" @toggle="toggleSection('devices', $event)">
    <UiButton :disabled="deviceBusy || busy" @click="loadDevices()">
      {{ t('androidAccount.loadDevices') }}
    </UiButton>
    <p v-if="deviceBusy" role="status" :class="$style.hint">
      {{ t('deviceLoading') }}
    </p>
    <p v-if="failure" role="alert" :class="$style.error">
      {{ t(failure) }}
    </p>
    <p v-if="devices?.length === 0" :class="$style.hint">
      {{ t('deviceEmpty') }}
    </p>
    <ul v-if="devices?.length" :class="$style.devices">
      <li v-for="device in devices" :key="device.id" :class="$style.device">
        <span :class="$style['device-icon']" aria-hidden="true">
          <Smartphone v-if="device.platform.toLowerCase() === 'android' || device.platform.toLowerCase() === 'ios'" :size="22" />
          <Monitor v-else :size="22" />
        </span>
        <div :class="$style['device-label']">
          <strong>{{ device.name }}</strong>
          <span :class="{ [$style.current]: device.id === deviceId && !device.revoked_at }">{{ device.platform }} · {{ device.revoked_at ? t('deviceRevoked') : device.id === deviceId ? t('deviceCurrent') : new Date(device.last_seen_at).toLocaleDateString() }}</span>
        </div>
        <template v-if="!device.revoked_at && device.id !== deviceId">
          <template v-if="confirmId === device.id">
            <p :class="$style.confirm">
              {{ t('deviceRevokeNamed', { name: device.name }) }}?
            </p>
            <div :class="$style.confirm">
              <UiButton :disabled="deviceBusy || busy" @click="revoke(device.id)">
                {{ t('deviceRevoke') }}
              </UiButton>
              <UiButton variant="ghost" :disabled="deviceBusy" @click="confirmId = undefined">
                {{ t('devicePairCancel') }}
              </UiButton>
            </div>
          </template>
          <UiButton v-else variant="ghost" :disabled="deviceBusy || busy" @click="confirmId = device.id">
            {{ t('deviceRevoke') }}
          </UiButton>
        </template>
      </li>
    </ul>
    <UiButton v-if="cursor" :disabled="deviceBusy || busy" @click="loadDevices(true)">
      {{ t('deviceMore') }}
    </UiButton>
  </UiDisclosure>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.hint, .device-label span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.form, .devices, .device-label {
  display: grid;
  gap: var(--space-sm);
  min-inline-size: 0;
}

.devices {
  padding: 0;
  margin: 0;
  list-style: none;
}

.card {
  border-radius: var(--radius-panel);
  border-color: var(--glass-border);
  background: var(--workspace-surface, var(--color-surface));
  background-image: var(--fill-panel);
  overflow: hidden;
}

.card :global(summary) {
  min-block-size: 52px;
  padding-inline: 18px;
  background: transparent;

  @include type.text-style(lead);
  @include type.text-weight(bold);
}

.card > :global(div) {
  padding: 8px 18px 16px;
  border-color: var(--glass-border);
}

.device {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-sm);
  padding-block: var(--space-sm);
  border-block-end: var(--border-width) solid var(--color-border);
  overflow-wrap: anywhere;
}

.device:last-child {
  border-block-end: 0;
}

.device-icon {
  display: grid;
  place-items: center;
  inline-size: 40px;
  block-size: 40px;
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-accent);
}

.device-label {
  gap: 2px;
}

.device-label .current {
  color: var(--color-accent);
}

.device :global(button) {
  min-block-size: 48px;
}

.confirm {
  grid-column: 1 / -1;
}

div.confirm {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.error {
  color: var(--color-negative);
}
</style>
