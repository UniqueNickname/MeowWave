export function deviceCodeSeconds(deadline: number, now: number): number {
  return Math.max(0, Math.ceil((deadline - now) / 1000))
}

export function devicePollDelay(interval: number): number {
  return (Number.isFinite(interval) ? Math.max(1, interval) : 5) * 1000
}
