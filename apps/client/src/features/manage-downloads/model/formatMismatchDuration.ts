// Preserve millisecond precision near the validation boundary.
export function formatMismatchDuration(ms: number): string {
  const absolute = Math.abs(ms)
  const minutes = Math.floor(absolute / 60000)
  const seconds = String(Math.floor(absolute / 1000) % 60).padStart(2, '0')
  const fraction = String(absolute % 1000).padStart(3, '0').replace(/0+$/, '')
  return `${ms < 0 ? '-' : ''}${minutes}:${seconds}${fraction ? `.${fraction}` : ''}`
}
