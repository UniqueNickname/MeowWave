<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidLyrics, AndroidPlaybackControl, AndroidPlaybackSnapshot } from '../../../shared/platform'
import { Minus, Plus } from '@lucide/vue'
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidLyrics } from '../../../shared/platform'
import { UiButton, UiIconButton } from '../../../shared/ui'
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
const current=computed(()=>androidCurrentLine(lines.value,props.snapshot?.position_ms??0,lyric.value?.offset_ms??0))
async function read(id:string, active:()=>boolean) {
  try {const response=await androidLyrics.read(id,props.offline);if(active())lyric.value=response.result}
  catch {if(active())failed.value=true}
  finally {if(active())busy.value=false}
}
watch(()=>props.snapshot?.current?.recording_id,(id,_,invalidate)=>{
  let active=true;invalidate(()=>{active=false});lyric.value=null;failed.value=false;paused.value=false
  if(id){busy.value=true;void read(id,()=>active)}
},{immediate:true})
watch(current, async index=>{
  if(paused.value || index<0)return
  await nextTick();container.value?.querySelector(`[data-line="${index}"]`)?.scrollIntoView({block:'center',behavior:'smooth'})
})
async function changeOffset(delta:number,reset=false) {
  const id=props.snapshot?.current?.recording_id
  if(!id||!lyric.value||offsetBusy.value)return
  offsetBusy.value=true
  try{const response=await androidLyrics.offset(id,reset?0:Math.min(10000,Math.max(-10000,lyric.value.offset_ms+delta)));if(props.snapshot?.current?.recording_id===id&&lyric.value)lyric.value={...lyric.value,offset_ms:response.result.offset_ms}}
  catch{failed.value=true}finally{offsetBusy.value=false}
}
function seek(time:number|null){if(time===null||!lyric.value)return;paused.value=false;void props.control({action:'seek',position_ms:Math.max(0,Math.min(props.snapshot?.duration_ms||Number.MAX_SAFE_INTEGER,time+lyric.value.offset_ms))})}
</script>

<template>
  <section :class="$style.panel">
    <h2>{{ snapshot?.current?.title }}</h2>
    <p v-if="busy" role="status">
      {{ t('androidMobile.loading') }}
    </p>
    <p v-else-if="failed && !lyric" role="alert">
      {{ t('androidPersonal.lyricsUnavailable') }}
    </p>
    <p v-else-if="!lyric || !lines.length">
      {{ t('androidPersonal.noLyrics') }}
    </p>
    <template v-else>
      <div v-if="lines.some(line=>line.time !== null)" :class="$style.timing">
        <UiIconButton :label="t('androidPersonal.lyricsEarlier')" :disabled="offsetBusy" @click="changeOffset(-100)">
          <Minus />
        </UiIconButton>
        <UiButton variant="ghost" :disabled="offsetBusy" @click="changeOffset(0,true)">
          {{ lyric.offset_ms }} ms
        </UiButton>
        <UiIconButton :label="t('androidPersonal.lyricsLater')" :disabled="offsetBusy" @click="changeOffset(100)">
          <Plus />
        </UiIconButton>
        <UiButton v-if="paused" @click="paused = false">
          {{ t('androidPersonal.followLyrics') }}
        </UiButton>
      </div>
      <div ref="container" :class="$style.lines" @touchstart.passive="paused = true" @wheel.passive="paused = true">
        <template v-for="(line,index) in lines" :key="index">
          <button v-if="line.time !== null" type="button" :data-line="index" :aria-current="index === current ? 'true' : undefined" :class="[$style.line,{[$style.current]:index === current}]" @click="seek(line.time)">
            {{ line.text }}
          </button>
          <p v-else :class="$style.line">
            {{ line.text }}
          </p>
        </template>
      </div>
      <p v-if="failed" role="alert">
        {{ t('androidPersonal.lyricsUnavailable') }}
      </p>
    </template>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display:grid;
  gap:12px;
  padding:16px;
  background:var(--fill-panel);
  border:1px solid var(--glass-border);
  border-radius:24px;
  min-block-size:0;
}

.panel h2 {
  margin:0;

  @include type.text-heading(title);
}

.timing {
  display:flex;
  gap:0;
  align-items:center;
  flex-wrap:wrap;
}

.lines {
  display:grid;
  gap:14px;
  max-block-size:60vh;
  overflow-y:auto;
  overscroll-behavior:contain;
}

.line {
  margin:0;
  min-block-size:40px;
  padding:0;
  border:0;
  background:transparent;
  color:var(--color-text-secondary);

  @include type.text-heading(section); @include type.text-align-start;
}

.current {
  color:var(--color-text-primary);
}

.timing > * + * {
  margin-inline-start: 8px;
}
</style>
