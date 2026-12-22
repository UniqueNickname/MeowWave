export type DiscographyFilter = 'all' | 'artistAlbums' | 'artistSingles' | 'artistOtherReleases' | 'artistGuestReleases'
export type DiscographyOrder = 'newest' | 'oldest'
type ReleaseGroup = Exclude<DiscographyFilter, 'all'>
export interface DiscographyEntry {
  title: string
  date?: string | null
}

export function selectDiscography<T extends DiscographyEntry>(
  groups: readonly { label: ReleaseGroup; items: T[] }[],
  filter: DiscographyFilter,
  query: string,
  order: DiscographyOrder,
  title: (entry: T) => string,
) {
  const normalize = (value: string) => value.normalize('NFKC').toLocaleLowerCase()
  const needle = normalize(query.trim())
  return groups
    .filter(group => filter === 'all' || filter === group.label)
    .flatMap(group => group.items.map(entry => ({ entry, group: group.label })))
    .filter(({ entry }) => !needle || normalize(title(entry)).includes(needle) || normalize(entry.title).includes(needle))
    .sort((a, b) => {
      const first = a.entry.date ?? ''
      const second = b.entry.date ?? ''
      // Unknown dates stay at the end independently of selected order.
      if (Boolean(first) !== Boolean(second)) return first ? -1 : 1
      const dates = order === 'newest' ? second.localeCompare(first) : first.localeCompare(second)
      return dates || title(a.entry).localeCompare(title(b.entry))
    })
}

export function discographyColumns(width: number, minimum: number, gap: number) {
  return Math.max(1, Math.floor((width + gap) / (minimum + gap)))
}

export function discographyPageCount(items: number, size: number) {
  return Math.max(1, Math.ceil(items / Math.max(1, size)))
}

export function discographyPageLinks(page: number, total: number) {
  if (total <= 7) return Array.from({ length: total }, (_, index) => index + 1)
  const numbers = [...new Set([1, 2, page - 1, page, page + 1, total - 1, total])]
    .filter(value => value >= 1 && value <= total).sort((a, b) => a - b)
  return numbers.flatMap((value, index) => index && value - numbers[index - 1]! > 1 ? ['gap' as const, value] : [value])
}
