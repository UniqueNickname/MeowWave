export type LibrarySort = 'title' | 'artist' | 'added' | 'released'

export function compareDate(left?: string | null, right?: string | null) {
  const a = left ? Date.parse(left) : Number.NaN
  const b = right ? Date.parse(right) : Number.NaN
  if (!Number.isFinite(a)) return Number.isFinite(b) ? 1 : 0
  if (!Number.isFinite(b)) return -1
  return b - a
}
