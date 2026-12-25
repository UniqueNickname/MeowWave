import type { StorageOverview, StoragePolicy } from '../src/shared/platform'
import { describe, expect, it } from 'vitest'
import { ref } from 'vue'
import { useStoragePolicyForm } from '../src/features/manage-storage/model/useStoragePolicyForm'

describe('storage cache policy', () => {
  it('validates cache bytes inside the total budget and preserves a versioned TTL', () => {
    const policy: StoragePolicy = {
      revision: 4, auto_fill_enabled: true, disk_budget_bytes: 10e9, max_concurrent_jobs: 2,
      cache_limit_bytes: 2e9, cache_ttl_ms: 86400000,
    }
    const overview = ref<StorageOverview | undefined>({ policy } as StorageOverview)
    const form = useStoragePolicyForm(overview)
    form.applyPolicy(policy)
    expect(form.dirty.value).toBe(false)
    form.cacheBudget.value = '11'
    expect(form.canSave.value).toBe(false)
    form.cacheBudget.value = '0'
    form.cacheTtl.value = '0'
    expect(form.canSave.value).toBe(false)
    form.cacheTtl.value = '12'
    expect(form.canSave.value).toBe(true)
    expect(form.dirty.value).toBe(true)
    expect(form.updatedPolicy(policy)).toMatchObject({
      revision: 4, cache_limit_bytes: 0, cache_ttl_ms: 43200000,
      disk_budget_bytes: 10e9,
    })
  })
})
