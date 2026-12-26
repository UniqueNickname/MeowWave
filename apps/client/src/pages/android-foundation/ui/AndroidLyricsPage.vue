<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidLyrics, AndroidPlaybackControl, AndroidPlaybackSnapshot } from '../../../shared/platform'
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidLyrics } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'
import { androidCurrentLine, androidLrc } from '../model/androidLrc'

const props=defineProps<{ snapshot?: AndroidPlaybackSnapshot,offline?:boolean, control:(command:AndroidPlaybackControl)=>Promise<void> }>()
const { t }=useI18n<{message:Messages},AppLocale>({useScope:'global'})
const lyric=ref<AndroidLyrics|null>(null)
const busy=ref(false)
const failed=ref(false)
const offsetBusy=ref(false)
const paused=ref(false)
const container=ref<HTMLElement>()
const lines = computed(() => {
  const value=lyric.value
  if(!value)return []
  const synced=androidLrc(value.text,value.format==='lrc')
  return synced.length ? synced : value.plain ? androidLrc(value.plain,false) : []
})
const synced = computed(() => lines.value.some(line => line.time !== null))
const current=computed(()=>androidCurrentLine(lines.value,props.snapshot?.position_ms??0,lyric.value?.offset_ms??0))
async function read(id:string, active:()=>boolean) {
  try {const response=await androidLyrics.read(id,props.offline);if(active())lyric.value=response.result}
  catch {if(active())failed.value=true}
  finally {if(active())busy.value=false}
}
watch(()=>props.snapshot?.current?.recording_id,(id,_,invalidate)=>{
  let active=true;invalidate(()=>{active=false});lyric.value=null;failed.value=false;paused.value=false
  busy.value=Boolean(id);if(id)void read(id,()=>active)
},{immediate:true})
watch(current, async index=>{
  if(paused.value || index<0)return
  await nextTick()
  const view = container.value
  const line = view?.querySelector<HTMLElement>(`[data-line="${index}"]`)
  if (!view || !line || paused.value) return
  const top = view.scrollTop + line.getBoundingClientRect().top - view.getBoundingClientRect().top
  const target = Math.max(0, top - (view.clientHeight - line.clientHeight) / 2)
  view.scrollTo({ top: target, behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' })
})
async function changeOffset(delta:number,reset=false) {
  const id=props.snapshot?.current?.recording_id
  if(!id||!lyric.value||offsetBusy.value)return
  offsetBusy.value=true
  failed.value=false
  try{const response=await androidLyrics.offset(id,reset?0:Math.min(10000,Math.max(-10000,lyric.value.offset_ms+delta)));if(props.snapshot?.current?.recording_id===id&&lyric.value)lyric.value={...lyric.value,offset_ms:response.result.offset_ms}}
  catch{failed.value=true}finally{offsetBusy.value=false}
}
async function follow() {
  paused.value = false
  await nextTick()
  const view = container.value
  const line = view?.querySelector<HTMLElement>(`[data-line="${current.value}"]`)
  if (view && line) view.scrollTop += line.getBoundingClientRect().top - view.getBoundingClientRect().top - (view.clientHeight - line.clientHeight) / 2
}
function seek(time:number|null){if(time===null||!lyric.value)return;paused.value=false;void props.control({action:'seek',position_ms:Math.max(0,Math.min(props.snapshot?.duration_ms||Number.MAX_SAFE_INTEGER,time+lyric.value.offset_ms))})}
</script>

<template>
  <section :class="$style.panel" :aria-label="t('androidPersonal.lyricsTitle')" :aria-busy="busy">
    <p v-if="busy" role="status" :class="$style.message">
      {{ t('androidMobile.loading') }}
    </p>
    <p v-else-if="failed && !lyric" role="alert" :class="$style.message">
      {{ t('androidPersonal.lyricsUnavailable') }}
    </p>
    <p v-else-if="!lyric || !lines.length" :class="$style.message">
      {{ t('androidPersonal.noLyrics') }}
    </p>
    <template v-else>
      <div ref="container" :class="$style.lines" @touchstart.passive="paused = true" @wheel.passive="paused = true">
        <template v-for="(line,index) in lines" :key="index">
          <button v-if="line.time !== null" type="button" :data-line="index" :aria-current="index === current ? 'true' : undefined" :class="[$style.line,{[$style.current]:index === current, [$style.past]:index < current}]" @click="seek(line.time)">
            {{ line.text }}
          </button>
          <p v-else :class="$style.line">
            {{ line.text }}
          </p>
        </template>
      </div>
      <div v-if="synced" :class="$style.footer">
        <UiButton v-if="paused" :class="$style.follow" @click="follow">
          {{ t('androidPersonal.followLyrics') }}
        </UiButton>
        <div :class="$style.timing">
          <strong>{{ t('androidPersonal.lyricsSync') }}</strong>
          <button type="button" :aria-label="t('androidPersonal.lyricsEarlier')" :disabled="offsetBusy" @click="changeOffset(-100)">
            −100
          </button>
          <button type="button" :class="$style.offset" :aria-label="`${lyric.offset_ms} ms`" :disabled="offsetBusy" @click="changeOffset(0,true)">
            {{ t('androidPersonal.lyricsOffset', { offset: lyric.offset_ms }) }}
          </button>
          <button type="button" :aria-label="t('androidPersonal.lyricsLater')" :disabled="offsetBusy" @click="changeOffset(100)">
            +100
          </button>
        </div>
      </div>
      <p v-if="failed" role="alert" :class="$style.message">
        {{ t('androidPersonal.lyricsUnavailable') }}
      </p>
    </template>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: flex;
  flex-direction: column;
  block-size: 100%;
  min-block-size: 0;
  padding: 16px 17px;
  background: var(--ag-mobile-panel-fill, var(--fill-panel));
  border: 1px solid var(--glass-border);
  border-radius: 28px;
}

.message {
  margin: 8px 0;
  color: var(--color-text-secondary);
  overflow-wrap: anywhere;
}

.lines {
  flex: 1 1 0;
  min-block-size: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding-block: 0 12px;
}

.line {
  display: block;
  inline-size: 100%;
  margin: 0;
  min-block-size: 39px;
  padding: 8px 0;
  border: 0;
  border-radius: 4px;
  background: transparent;
  color: var(--color-text-primary);
  overflow-wrap: anywhere;

  @include type.text-style(body);
  @include type.text-align-start;
}

.past {
  color: var(--color-text-muted);
}

.current {
  color: var(--color-accent);

  @include type.text-heading(section);
}

.footer {
  flex: none;
  border-block-start: 1px solid var(--glass-border);
  padding-block: 24px 8px;
}

.follow {
  inline-size: 100%;
  margin-block-end: 6px;
}

.timing {
  display: grid;
  grid-template-columns: minmax(0,1fr) repeat(3,minmax(48px,auto));
  align-items: center;
  min-block-size: 48px;
}

.timing strong {
  overflow-wrap: anywhere;

  @include type.text-style(body);
  @include type.text-weight(bold);
}

.timing button {
  min-block-size: 48px;
  padding: 0 6px;
  border-radius: var(--radius-control);
  border: 0;
  background: transparent;
  color: var(--color-text-primary);

  @include type.text-style(secondary);
  @include type.text-tabular;
}

.timing button:disabled {
  opacity: 0.6;
}

.timing .offset {
  color: var(--color-accent);
}

@media (height <= 680px) {
  .footer {
    padding-block: 8px 0;
  }
}
</style>
