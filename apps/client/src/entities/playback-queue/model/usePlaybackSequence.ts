import { computed, ref, watch } from 'vue'

export type RepeatMode = 'off' | 'all' | 'one'

function shuffleIds(ids: string[], random: () => number) {
  const result = [...ids]
  for (let index = result.length - 1; index > 0; index--) {
    const target = Math.floor(random() * (index + 1))
    const value = result[index]!
    result[index] = result[target]!
    result[target] = value
  }
  return result
}

/** Session-level playback ordering; the existing queue remains the persisted source of items. */
export function usePlaybackSequence<T extends { id: string }>(items: () => T[], random = Math.random) {
  const currentId = ref<string>()
  const shuffle = ref(false)
  const repeat = ref<RepeatMode>('off')
  const shuffled = ref<string[]>([])
  const unavailable = ref(new Set<string>())
  let played: string[] = []
  const natural = computed(() => items().map(item => item.id))
  const order = computed(() => shuffle.value ? shuffled.value : natural.value)
  const byId = computed(() => new Map(items().map(item => [item.id, item])))
  const currentIndex = computed(() => currentId.value ? order.value.indexOf(currentId.value) : -1)

  watch(natural, (ids) => {
    const valid = new Set(ids)
    if (currentId.value && !valid.has(currentId.value)) currentId.value = undefined
    played = played.filter(id => valid.has(id))
    unavailable.value = new Set([...unavailable.value].filter(id => valid.has(id)))
    if (!shuffle.value) return
    const retained = shuffled.value.filter(id => valid.has(id))
    const known = new Set(retained)
    shuffled.value = [...retained, ...shuffleIds(ids.filter(id => !known.has(id)), random)]
  }, { flush: 'sync' })

  function select(id?: string) {
    currentId.value = id && natural.value.includes(id) ? id : undefined
  }

  function start(id: string) {
    played = []
    unavailable.value = new Set()
    select(id)
    if (shuffle.value) {
      shuffled.value = [id, ...shuffleIds(natural.value.filter(item => item !== id), random)]
    }
  }

  function toggleShuffle() {
    if (!shuffle.value) {
      const current = currentId.value
      const history = played.filter(id => id !== current)
      const visited = new Set([...history, current])
      shuffled.value = [
        ...history, ...(current ? [current] : []),
        ...shuffleIds(natural.value.filter(id => !visited.has(id)), random),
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

  function markPlayed(id: string) {
    if (!byId.value.has(id)) return
    played = [...played.filter(previous => previous !== id), id]
    if (unavailable.value.has(id)) unavailable.value = new Set([...unavailable.value].filter(item => item !== id))
  }

  function skip(id: string) {
    if (byId.value.has(id)) unavailable.value = new Set([...unavailable.value, id])
  }

  function availableItems(ids: string[]) {
    return ids.flatMap((id) => {
      const item = byId.value.get(id)
      return item && !unavailable.value.has(id) ? [item] : []
    })
  }

  const upcomingItems = computed(() => {
    const index = currentIndex.value
    const ids = order.value.slice(index + 1)
    if (repeat.value === 'all' && index > 0) ids.push(...order.value.slice(0, index))
    return availableItems(ids)
  })
  const displayItems = computed(() => {
    const index = currentIndex.value
    const ids = order.value
    // At repeat-all wrap, render the current round followed by the next.
    return availableItems(repeat.value === 'all' && index > 0 ? [...ids.slice(index), ...ids.slice(0, index)] : ids)
  })

  function move(id: string, direction: -1 | 1) {
    if (!shuffle.value) return
    const displayed = displayItems.value
    const index = displayed.findIndex(item => item.id === id)
    const target = index >= 0 ? displayed[index + direction] : undefined
    if (!target) return
    const ids = [...shuffled.value]
    const remove = ids.indexOf(id)
    ids.splice(remove, 1)
    const insert = ids.indexOf(target.id) + (direction === 1 ? 1 : 0)
    ids.splice(insert, 0, id)
    shuffled.value = ids
  }

  const nextItem = computed(() => upcomingItems.value[0]
    ?? (repeat.value === 'all' && order.value.length === 1 && currentId.value && !unavailable.value.has(currentId.value)
      ? byId.value.get(currentId.value) : undefined))
  const previousItem = computed(() => {
    const index = currentIndex.value
    if (index < 0) return undefined
    const ids = order.value.slice(0, index).reverse()
    if (repeat.value === 'all') ids.push(...order.value.slice(index + 1).reverse())
    return availableItems(ids)[0] ?? (repeat.value === 'all' && order.value.length === 1 && currentId.value && !unavailable.value.has(currentId.value)
      ? byId.value.get(currentId.value) : undefined)
  })

  return {
    displayItems, upcomingItems, currentId, shuffle, repeat, select, start, toggleShuffle, prioritize, cycleRepeat,
    markPlayed, skip, move, nextItem, previousItem,
  }
}
