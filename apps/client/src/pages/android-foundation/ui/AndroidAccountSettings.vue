<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDevice } from '../../../shared/platform'
import { ref, watch } from 'vue'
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
const devicesOpen = ref(false)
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
})

function toggleSection(section: 'address' | 'devices', event: Event) {
  if (!(event.target instanceof HTMLDetailsElement)) return
  const open = event.target.open
  if (section === 'address') {
    addressOpen.value = open
    if (open) devicesOpen.value = false
  } else {
    devicesOpen.value = open
    if (open) addressOpen.value = false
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
  try {
    const page = await androidAccount.devices(more ? cursor.value : null)
    const previous = more ? devices.value ?? [] : []
    devices.value = [...previous, ...page.items.filter(item => !previous.some(old => old.id === item.id))]
    cursor.value = page.next_cursor
  } catch (reason) {
    failure.value = accountError(typeof reason === 'string' ? reason : reason instanceof Error ? reason.message : null) || 'deviceLoadFailed'
  } finally {
    deviceBusy.value = false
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
  <UiDisclosure :label="t('androidAccount.changeServer')" :open="addressOpen" @toggle="toggleSection('address', $event)">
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
  <UiDisclosure :label="t('deviceHeading')" :open="devicesOpen" @toggle="toggleSection('devices', $event)">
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
        <strong>{{ device.name }}</strong>
        <span>{{ device.platform }} · {{ device.revoked_at ? t('deviceRevoked') : device.id === deviceId ? t('deviceCurrent') : new Date(device.last_seen_at).toLocaleDateString() }}</span>
        <template v-if="!device.revoked_at && device.id !== deviceId">
          <template v-if="confirmId === device.id">
            <p>{{ t('deviceRevokeNamed', { name: device.name }) }}?</p>
            <UiButton :disabled="deviceBusy || busy" @click="revoke(device.id)">
              {{ t('deviceRevoke') }}
            </UiButton>
            <UiButton variant="ghost" :disabled="deviceBusy" @click="confirmId = undefined">
              {{ t('devicePairCancel') }}
            </UiButton>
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

.hint, .device span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.form, .devices, .device {
  display: grid;
  gap: var(--space-sm);
  min-inline-size: 0;
}

.devices {
  padding: 0;
  margin: 0;
  list-style: none;
}

.device {
  padding: var(--space-sm);
  border-block-end: var(--border-width) solid var(--color-border);
  overflow-wrap: anywhere;
}

.error {
  color: var(--color-negative);
}
</style>
