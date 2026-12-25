import type { Ref } from 'vue'
import type { StorageOverview, StoragePolicy } from '../../../shared/platform'
import { computed, ref } from 'vue'

const DEFAULT_CACHE_BYTES = 2e9
const DEFAULT_CACHE_TTL = 24 * 3600000

export function useStoragePolicyForm(overview: Ref<StorageOverview | undefined>) {
  const budget = ref('')
  const concurrency = ref('')
  const enabled = ref(false)
  const cacheBudget = ref('')
  const cacheTtl = ref('')
  const bytes = computed(() => Math.round(Number(budget.value) * 1e9))
  const jobs = computed(() => Number(concurrency.value))
  const cacheBytes = computed(() => Math.round(Number(cacheBudget.value) * 1e9))
  const ttl = computed(() => Math.round(Number(cacheTtl.value) * 3600000))
  const canSave = computed(() => Number.isSafeInteger(bytes.value) && bytes.value > 0
    && Number.isInteger(jobs.value) && jobs.value >= 1 && jobs.value <= 16
    && cacheBudget.value.trim() !== '' && Number.isSafeInteger(cacheBytes.value)
    && cacheBytes.value >= 0 && cacheBytes.value <= bytes.value
    && Number.isSafeInteger(ttl.value) && ttl.value >= 60000 && ttl.value <= 2592000000)
  const dirty = computed(() => {
    const policy = overview.value?.policy
    return !!policy && (enabled.value !== policy.auto_fill_enabled
      || bytes.value !== policy.disk_budget_bytes || jobs.value !== policy.max_concurrent_jobs
      || cacheBytes.value !== (policy.cache_limit_bytes ?? DEFAULT_CACHE_BYTES)
      || ttl.value !== (policy.cache_ttl_ms ?? DEFAULT_CACHE_TTL))
  })
  function applyPolicy(policy: StoragePolicy) {
    enabled.value = policy.auto_fill_enabled
    budget.value = String(policy.disk_budget_bytes / 1e9)
    concurrency.value = String(policy.max_concurrent_jobs)
    cacheBudget.value = String((policy.cache_limit_bytes ?? DEFAULT_CACHE_BYTES) / 1e9)
    cacheTtl.value = String((policy.cache_ttl_ms ?? DEFAULT_CACHE_TTL) / 3600000)
  }
  function updatedPolicy(policy: StoragePolicy): StoragePolicy {
    return {
      ...policy,
      auto_fill_enabled: enabled.value,
      disk_budget_bytes: bytes.value,
      max_concurrent_jobs: jobs.value,
      ...(policy.cache_limit_bytes !== undefined || cacheBytes.value !== DEFAULT_CACHE_BYTES
        ? { cache_limit_bytes: cacheBytes.value } : {}),
      ...(policy.cache_ttl_ms !== undefined || ttl.value !== DEFAULT_CACHE_TTL
        ? { cache_ttl_ms: ttl.value } : {}),
    }
  }
  return { budget, concurrency, enabled, cacheBudget, cacheTtl, canSave, dirty, applyPolicy, updatedPolicy }
}
