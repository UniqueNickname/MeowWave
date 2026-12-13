import { computed, ref, watch } from 'vue'

export type RepeatMode = 'off' | 'all' | 'one'

function shuffleIds(ids: string[]) {
  const result = [...ids]
  for (let index = result.length - 1; index > 0; index--) {
    const target = Math.floor(Math.random() * (index + 1))
    const value = result[index]!
    result[index] = result[target]!
    result[target] = value
  }
  return result
}

/** Session-level playback ordering; the existing queue remains the persisted source of items. */
export function usePlaybackSequence<T extends { id: string }>(items: () => T[]) {
  const currentId = ref<string>()
  const shuffle = ref(false)
  const repeat = ref<RepeatMode>('off')
  const shuffled = ref<string[]>([])
  const natural = computed(() => items().map(item => item.id))
  const order = computed(() => shuffle.value ? shuffled.value : natural.value)

  watch(natural, (ids) => {
    const valid = new Set(ids)
    if (currentId.value && !valid.has(currentId.value)) currentId.value = undefined
    if (!shuffle.value) return
    const retained = shuffled.value.filter(id => valid.has(id))
    const known = new Set(retained)
    shuffled.value = [...retained, ...shuffleIds(ids.filter(id => !known.has(id)))]
  }, { flush: 'sync' })

  function select(id?: string) {
    currentId.value = id && natural.value.includes(id) ? id : undefined
  }

  function start(id: string) {
    select(id)
    if (shuffle.value) {
      shuffled.value = [id, ...shuffleIds(natural.value.filter(item => item !== id))]
    }
  }

  function toggleShuffle() {
    if (!shuffle.value) {
      const current = currentId.value
      shuffled.value = [
        ...(current ? [current] : []),
        ...shuffleIds(natural.value.filter(id => id !== current)),
      ]
    }
    shuffle.value = !shuffle.value
  }

  function prioritize(id: string) {
    if (!shuffle.value) return
    const list = shuffled.value.filter(item => item !== id)
    const index = currentId.value ? list.indexOf(currentId.value) : -1
    list.splice(index + 1, 0, id)
    shuffled.value = list
  }

  function cycleRepeat() {
    repeat.value = repeat.value === 'off' ? 'all' : repeat.value === 'all' ? 'one' : 'off'
  }

  function adjacent(direction: -1 | 1) {
    const ids = order.value
    if (!ids.length) return undefined
    const index = currentId.value ? ids.indexOf(currentId.value) : -1
    let target = index + direction
    if (index < 0 && direction < 0) return undefined
    if (target < 0 || target >= ids.length) {
      if (repeat.value !== 'all') return undefined
      target = direction > 0 ? 0 : ids.length - 1
    }
    const id = ids[target]
    return items().find(item => item.id === id)
  }

  const upcomingItems = computed(() => {
    const ids = order.value
    const index = currentId.value ? ids.indexOf(currentId.value) : -1
    if (index < 0) return []
    const upcoming = ids.slice(index + 1)
    if (repeat.value === 'all') upcoming.push(...ids.slice(0, index))
    const byId = new Map(items().map(item => [item.id, item]))
    return upcoming.flatMap(id => {
      const item = byId.get(id)
      return item ? [item] : []
    })
  })

  return {
    upcomingItems, currentId, shuffle, repeat, select, start, toggleShuffle, prioritize, cycleRepeat,
    nextItem: computed(() => adjacent(1)),
    previousItem: computed(() => adjacent(-1)),
  }
}
