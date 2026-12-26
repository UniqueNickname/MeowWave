<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { StorageNode } from '../../../shared/platform'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'

defineProps<{ node: StorageNode, mutedClass: string, errorClass: string }>()

const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const dateFormat = computed(() => new Intl.DateTimeFormat(locale.value, { dateStyle: 'short', timeStyle: 'short' }))
const dependencies = [
  { key: 'ffmpeg', name: 'FFmpeg' },
  { key: 'ffprobe', name: 'FFprobe' },
  { key: 'ytdlp', name: 'yt-dlp' },
  { key: 'flacora', name: 'Flacora' },
] as const

function dependencyStatus(value: boolean | undefined) {
  return t(value === true
    ? 'storageNodeDependencyAvailable'
    : value === false ? 'storageNodeDependencyUnavailable' : 'storageNodeNotReported')
}
</script>

<template>
  <p v-if="node.role" :class="mutedClass">
    {{ t(node.role === 'external' ? 'storageRoleExternal' : 'storageRoleBuiltin') }}
  </p>
  <p :class="mutedClass">
    {{ t('storageNodePlatform', { platform: node.capabilities?.platform ?? t('storageNodeNotReported'), architecture: node.capabilities?.architecture ?? t('storageNodeNotReported') }) }}
    · {{ t('storageNodeVersion', { version: node.capabilities?.version ?? t('storageNodeNotReported') }) }}
  </p>
  <p :class="mutedClass">
    {{ t('storageNodeSources', { sources: node.capabilities?.sources ? node.capabilities.sources.join(', ') || t('storageNodeNoSources') : t('storageNodeNotReported') }) }}
  </p>
  <p :class="mutedClass">
    {{ t('storageNodeDependencies') }}:
    <template v-for="(dependency, index) in dependencies" :key="dependency.key">
      <template v-if="index > 0">
        ·
      </template>
      {{ t('storageNodeDependency', { name: dependency.name, status: dependencyStatus(node.capabilities?.[dependency.key]) }) }}
    </template>
  </p>
  <p :class="mutedClass">
    {{ t('storageNodeCapacity', { active: node.active_jobs ?? t('storageNodeNotReported'), free: node.free_slots ?? t('storageNodeNotReported') }) }}
  </p>
  <p v-if="node.active_job_details?.length" :class="mutedClass">
    {{ t('storageNodeCurrentJobs', { jobs: node.active_job_details.map(job => job.title).join(', ') }) }}
  </p>
  <p :class="mutedClass">
    {{ t('storageNodeLastActivity', { time: node.last_heartbeat ? dateFormat.format(node.last_heartbeat) : t('storageNodeNotReported') }) }}
  </p>
  <p :class="node.last_error_code ? errorClass : mutedClass">
    {{ t('storageNodeLastError', { error: node.last_error_code ?? t('storageNodeNoErrors') }) }}
  </p>
</template>
