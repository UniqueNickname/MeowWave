<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AccountPairingQr, AccountPairingStatus } from '../../../shared/platform'
import { computed, onBeforeUnmount, ref, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { approveAccountPairing, cancelAccountPairing, createAccountPairing, readAccountPairing, requiresProfileRefresh } from '../../../shared/platform'
import { UiButton, UiField, UiModal } from '../../../shared/ui'
import { pairingQrPath } from '../model/pairingQr'

const props = defineProps<{ serverUrl: string }>()
const emit = defineEmits<{ close: []; paired: []; expired: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const label = useId()
const phoneUrl = ref(/^https:\/\//i.test(props.serverUrl) ? props.serverUrl : '')
const pairing = ref<AccountPairingQr>()
const status = ref<AccountPairingStatus>()
const busy = ref(false)
const paired = ref(false)
const error = ref<keyof Messages>()
let generation = 0
let timer: ReturnType<typeof setTimeout> | undefined
let clock: ReturnType<typeof setInterval> | undefined
const now = ref(Date.now())
const remaining = computed(() => pairing.value ? Math.max(0, Math.ceil((Date.parse(pairing.value.expires_at) - now.value) / 1000)) : 0)
const qr = computed(() => pairing.value ? pairingQrPath(pairing.value.qr_payload) : undefined)

function stopPolling() {
  generation++
  clearTimeout(timer)
  clearInterval(clock)
  timer = undefined
  clock = undefined
}

function pairingError(reason: unknown): keyof Messages {
  const code = reason && typeof reason === 'object' && 'code' in reason ? reason.code : reason
  if (requiresProfileRefresh(code)) emit('expired')
  switch (code) {
    case 'PAIRING_ENDPOINT_INVALID': return 'devicePairEndpointInvalid'
    case 'PAIRING_SERVER_MISMATCH': return 'devicePairServerMismatch'
    case 'PAIRING_UNAVAILABLE': return 'devicePairExpired'
    case 'AUTH_FORBIDDEN': return 'authDesktopEnrollmentRequired'
    case 'SERVER_UNREACHABLE': return 'devicePairServerUnreachable'
    case 'RATE_LIMIT_EXCEEDED': return 'authRateLimit'
    default: return 'devicePairFailed'
  }
}

function finish() {
  stopPolling()
  pairing.value = undefined
  status.value = undefined
  paired.value = true
  error.value = undefined
  emit('paired')
}

async function poll(stamp: number) {
  const id = pairing.value?.id
  if (!id || stamp !== generation) return
  if (busy.value) { timer = setTimeout(() => { void poll(stamp) }, 1000); return }
  try {
    const result = await readAccountPairing(id)
    if (stamp !== generation || pairing.value?.id !== id) return
    if (result.state === 'consumed') { finish(); return }
    if (result.state === 'cancelled') { stopPolling(); pairing.value = undefined; error.value = 'devicePairExpired'; return }
    status.value = result
    error.value = undefined
  } catch (reason) {
    if (stamp !== generation) return
    error.value = pairingError(reason)
    if (error.value === 'devicePairExpired' || remaining.value <= 0) { stopPolling(); pairing.value = undefined; return }
  }
  if (stamp === generation && pairing.value) timer = setTimeout(() => { void poll(stamp) }, 2000)
}

async function create() {
  if (busy.value || !phoneUrl.value.trim()) return
  stopPolling()
  const stamp = generation
  error.value = undefined
  status.value = undefined
  busy.value = true
  try {
    const result = await createAccountPairing(phoneUrl.value.trim())
    if (stamp !== generation) { void cancelAccountPairing(result.id).catch(() => undefined); return }
    pairing.value = result
    now.value = Date.now()
    clock = setInterval(() => { now.value = Date.now() }, 1000)
    timer = setTimeout(() => { void poll(stamp) }, 100)
  } catch (reason) { if (stamp === generation) error.value = pairingError(reason) }
  finally { if (stamp === generation) busy.value = false }
}

async function approve() {
  const id = pairing.value?.id
  const code = status.value?.code
  if (!id || !code || busy.value || status.value?.state !== 'claimed') return
  const stamp = generation
  busy.value = true
  try {
    const result = await approveAccountPairing(id, code)
    if (stamp !== generation) return
    if (result.state === 'consumed') { finish(); return }
    status.value = result
  } catch (reason) { if (stamp === generation) error.value = pairingError(reason) }
  finally { if (stamp === generation) busy.value = false }
}

async function close() {
  const id = pairing.value?.id
  stopPolling()
  pairing.value = undefined
  if (id) await cancelAccountPairing(id).catch(() => undefined)
  emit('close')
}

onBeforeUnmount(() => {
  const id = pairing.value?.id
  stopPolling()
  pairing.value = undefined
  if (id) void cancelAccountPairing(id).catch(() => undefined)
})
</script>

<template>
  <UiModal :aria-labelledby="label" :dismissible="!busy" @close="close">
    <div :class="$style.dialog">
      <h2 :id="label">
        {{ t('devicePairTitle') }}
      </h2>
      <p v-if="paired" role="status">
        {{ t('devicePairSuccess') }}
      </p>
      <template v-else-if="!pairing">
        <p>{{ t('devicePairEndpointHint') }}</p>
        <UiField id="device-pair-url" v-model="phoneUrl" :label="t('devicePairEndpoint')" type="url" placeholder="https://music.example.com" :disabled="busy" />
        <UiButton id="device-pair-create" variant="primary" :disabled="busy || !phoneUrl.trim()" @click="create">
          {{ t(busy ? 'authChecking' : 'devicePairCreate') }}
        </UiButton>
      </template>
      <template v-else>
        <p v-if="!status?.code && remaining > 0">
          {{ t('devicePairScanHint') }}
        </p>
        <svg v-if="qr && !status?.code && remaining > 0" :class="$style.qr" :viewBox="qr.viewBox" role="img" :aria-label="t('devicePairQr')" shape-rendering="crispEdges">
          <rect width="100%" height="100%" fill="#fff" />
          <path :d="qr.path" fill="#000" />
        </svg>
        <p v-if="remaining > 0 && !status?.code" role="status">
          {{ t('devicePairWaiting', { seconds: remaining }) }}
        </p>
        <p v-else-if="status?.state === 'approved'" role="status">
          {{ t('devicePairApproved') }}
        </p>
        <div v-else-if="status?.state === 'claimed' && status.code" :class="$style.claim">
          <strong>{{ status.device_name }}</strong>
          <strong :class="$style.code">{{ status.code }}</strong>
          <p>{{ t('devicePairCompare') }}</p>
          <UiButton id="device-pair-approve" variant="primary" :disabled="busy || remaining <= 0" @click="approve">
            {{ t('devicePairApprove') }}
          </UiButton>
        </div>
        <p v-if="remaining <= 0" role="status">
          {{ t('devicePairExpired') }}
        </p>
      </template>
      <p v-if="error" :class="$style.error" role="alert">
        {{ t(error) }}
      </p>
      <UiButton variant="ghost" :disabled="busy" @click="close">
        {{ t(paired ? 'close' : 'devicePairCancel') }}
      </UiButton>
    </div>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.dialog {
  display: grid;
  gap: var(--space-md);
}

.dialog h2, .dialog p {
  margin: 0;
}

.qr {
  display: block;
  inline-size: min(100%, 16rem);
  aspect-ratio: 1;
  margin-inline: auto;
}

.claim {
  display: grid;
  justify-items: center;
  gap: var(--space-sm);

  @include type.text-align-center;
}

.code {
  @include type.text-style(title);
}

.error {
  color: var(--color-error);
}
</style>
