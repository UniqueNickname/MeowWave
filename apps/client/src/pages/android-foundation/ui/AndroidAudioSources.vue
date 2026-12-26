<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidAudioSource, AndroidAudioSourcePolicy, AndroidAudioSourceSettings, AndroidDownloadControl, AndroidDownloadSnapshot } from '../../../shared/platform'
import { Activity, Check, GripVertical, RotateCcw } from '@lucide/vue'
import { computed, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidDownloads } from '../../../shared/platform'
import { UiButton, UiPanel, UiSwitch } from '../../../shared/ui'
import { androidSourceName, moveAndroidSource } from '../model/androidSourcePresentation'
import AndroidSourceRequest from './AndroidSourceRequest.vue'

const props=defineProps<{ snapshot?: AndroidDownloadSnapshot, busy:boolean, error:string, offline?:boolean, command:(value:AndroidDownloadControl)=>Promise<void> }>()
const {t}=useI18n<{message:Messages},AppLocale>({useScope:'global'})
const draft=ref<AndroidAudioSourceSettings>()
const policy=ref<AndroidAudioSourcePolicy>()
const policyBusy=ref(false)
const policyError=ref(false)
const diagnostics=ref(false)
const drag=ref<AndroidAudioSource>()
const latest=computed(()=>props.snapshot?.items.filter(row=>row.acquisition).sort((a,b)=>(b.acquisition?.updated_at ?? 0)-(a.acquisition?.updated_at ?? 0))[0])
const serial=(value?:AndroidAudioSourceSettings)=>value ? JSON.stringify(value) : ''
const displayedOrder=computed(()=>draft.value?.inherit_server && policy.value
  ? [...draft.value.order].sort((a,b)=>(rule(a)?.priority ?? 101)-(rule(b)?.priority ?? 101))
  : draft.value?.order ?? [])
const dirty=computed(()=>serial(draft.value)!==serial(props.snapshot?.source_settings))
watch(()=>props.snapshot?.source_settings,(next,previous)=>{
  if(next && (!draft.value || serial(draft.value)===serial(previous) || serial(draft.value)===serial(next)))draft.value={...next,order:[...next.order],enabled:[...next.enabled]}
},{immediate:true})
async function refresh(){
  if(policyBusy.value)return
  policyBusy.value=true
  policyError.value=false
  policy.value=undefined
  try {policy.value=await androidDownloads.sourcePolicy()}
  catch {policyError.value=true}
  finally {policyBusy.value=false}
}
onMounted(()=>{if(!props.offline)void refresh()})
watch(()=>props.offline,offline=>{if(offline)policy.value=undefined;else void refresh()})
function save(){if(draft.value)void props.command({action:'configure_sources',...draft.value})}
function restore(){if(draft.value)draft.value={...draft.value,inherit_server:true}}
function toggle(source:AndroidAudioSource,active:boolean){
  if(!draft.value)return
  const enabled=new Set(draft.value.enabled)
  if(active)enabled.add(source);else enabled.delete(source)
  draft.value={...draft.value,enabled:draft.value.order.filter(id=>enabled.has(id))}
}
function rule(source:AndroidAudioSource){return policy.value?.rules.find(row=>row.source===source)}
function move(source:AndroidAudioSource,index:number){if(draft.value)draft.value=moveAndroidSource(draft.value,source,index)}
function beginDrag(event:PointerEvent,source:AndroidAudioSource){
  if(props.busy || draft.value?.inherit_server)return
  drag.value=source
  const list=(event.currentTarget as HTMLElement).closest<HTMLElement>('[data-source-order]')
  list?.setPointerCapture(event.pointerId)
}
function dragMove(event:PointerEvent){
  if(!drag.value)return
  const row=document.elementFromPoint(event.clientX,event.clientY)?.closest<HTMLElement>('[data-source-index]')
  if(row)move(drag.value,Number(row.dataset.sourceIndex))
}
function moveKey(event:KeyboardEvent,source:AndroidAudioSource,index:number){
  if(event.key!=='ArrowUp' && event.key!=='ArrowDown')return
  event.preventDefault()
  move(source,index+(event.key==='ArrowUp'?-1:1))
}
async function inspect(){diagnostics.value=true;if(!props.offline)await refresh()}
</script>

<template>
  <div :class="$style.page">
    <UiPanel :class="$style.panel">
      <h2>{{ t('androidSources.subtitle') }}</h2>
      <p>{{ t('androidSources.description') }}</p>
      <div v-if="draft" :class="$style.inherit">
        <div><strong>{{ t('androidSources.inherit') }}</strong><p>{{ t('androidSources.inheritHint') }}</p></div>
        <UiSwitch id="android-source-inherit" v-model="draft.inherit_server" :disabled="busy" :label="t('androidSources.inherit')" />
      </div>
      <h3>{{ t('androidSources.download') }}</h3>
      <p v-if="draft?.inherit_server && !policy && !policyBusy">
        {{ t('androidSources.serverUnknown') }}
      </p>
      <p v-if="!draft">
        {{ t('androidSources.loading') }}
      </p>
      <template v-else>
        <div data-source-order @pointermove="dragMove" @pointerup="drag = undefined" @pointercancel="drag = undefined" @lostpointercapture="drag = undefined">
          <div v-for="(source,index) in displayedOrder" :key="source" :class="$style.row" :data-source-index="index">
            <span :class="$style.rank">{{ index + 1 }}</span>
            <div :class="$style.text">
              <strong>{{ androidSourceName(source) }}</strong>
              <span v-if="policy && !rule(source)?.enabled">{{ t('androidSources.serverRestriction') }}</span>
            </div>
            <UiSwitch :id="`android-source-${source}`" :model-value="draft.inherit_server ? rule(source)?.enabled === true : draft.enabled.includes(source)" :label="androidSourceName(source)" :disabled="busy || draft.inherit_server" @update:model-value="value=>toggle(source,value)" />
            <button type="button" :class="$style.grip" :aria-label="t('androidSources.move',{source:androidSourceName(source)})" :disabled="busy || draft.inherit_server" @pointerdown="event => beginDrag(event,source)" @keydown="event => moveKey(event,source,index)">
              <GripVertical :size="20" />
            </button>
          </div>
        </div>
        <p v-if="!draft.inherit_server && !draft.enabled.length">
          {{ t('androidSources.noSources') }}
        </p>
      </template>
      <p>{{ t('androidSources.playbackHint') }}</p>
      <p>{{ t('androidSources.sharedJob') }}</p>
      <p v-if="error" role="alert">
        {{ t(error) }}
      </p>
      <p v-else-if="draft" role="status">
        {{ t(dirty ? 'androidSources.unsaved' : 'androidSources.saved') }}
      </p>
      <div :class="$style.actions">
        <UiButton variant="soft" @click="inspect">
          <Activity :size="18" />{{ t('androidSources.diagnostics') }}
        </UiButton>
        <UiButton variant="primary" :disabled="busy || !draft || !dirty" @click="save">
          <Check :size="18" />{{ t('androidSources.save') }}
        </UiButton>
      </div>
      <UiButton v-if="draft && !draft.inherit_server" variant="ghost" :disabled="busy" @click="restore">
        <RotateCcw :size="18" />{{ t('androidSources.restore') }}
      </UiButton>
    </UiPanel>
    <UiPanel v-if="diagnostics" :class="$style.panel">
      <h2>{{ t('androidSources.serverPolicy') }}</h2>
      <p v-if="policyBusy" role="status">
        {{ t('androidSources.loading') }}
      </p>
      <p v-else-if="policyError || !policy" role="status">
        {{ t('androidSources.serverUnknown') }}
      </p>
      <template v-else>
        <p>{{ t('androidSources.policyVersion',{version:policy.version}) }}</p>
        <div v-for="row in [...policy.rules].sort((a,b)=>a.priority - b.priority)" :key="row.source" :class="$style.rule">
          <strong>{{ androidSourceName(row.source) }}</strong>
          <span>{{ t(row.enabled ? 'androidSources.serverAllowed' : 'androidSources.serverRestriction') }}</span>
        </div>
      </template>
      <p>{{ t('androidSources.policyHint') }}</p>
      <template v-if="latest?.acquisition">
        <h3>{{ latest.title }}</h3>
        <AndroidSourceRequest :acquisition="latest.acquisition" detailed />
      </template>
      <p v-else>
        {{ t('androidSources.noRequests') }}
      </p>
    </UiPanel>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.page, .panel {
  display: grid;
  min-inline-size: 0;
  gap: 14px;
}

.panel {
  padding: 18px 14px;
  border-radius: 28px;
}

.panel h2,.panel h3,.panel p {
  margin: 0;
}

.panel h2 {
  @include type.text-heading(section);
}

.panel h3 {
  @include type.text-style(action);
  @include type.text-weight(bold);
}

.panel p, .rank, .text span, .rule span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.inherit, .rule {
  display: flex;
  align-items: center;
  justify-content: space-between;
  min-inline-size: 0;
}

.inherit > div {
  padding-inline-end: 10px;
}

.row {
  display: grid;
  grid-template-columns: 18px minmax(0,1fr) auto 48px;
  min-block-size: 48px;
  align-items: center;
  gap: 8px;
  border-block-end: 1px solid var(--glass-border);
}

.text {
  display: grid;
  min-inline-size: 0;
  gap: 2px;
  overflow-wrap: anywhere;
}

.text strong {
  @include type.text-style(action);
  @include type.text-weight(bold);
}

.grip {
  min-inline-size: 48px;
  min-block-size: 48px;
  touch-action: none;
  cursor: grab;
  background: transparent;
  border: 0;
  color: var(--color-text-secondary);
  display: grid;
  place-items: center;
}

.actions {
  display: flex;
  gap: 8px;
}

.actions > button {
  min-block-size: 48px;
  flex: 1;
  min-inline-size: 0;
  padding-inline: 8px;
  border-radius: var(--radius-pill);
}

.rule {
  flex-wrap: wrap;
  gap: 4px 12px;
}
</style>
