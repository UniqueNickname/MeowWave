// Retry only failed optional images, never block rendering collection data.
export function retryOptionalArtwork(
  load: () => Promise<string | null>,
  publish: (artwork: string) => void,
): () => void {
  let active = true
  let timer: ReturnType<typeof setTimeout> | undefined
  let attempt = 0
  const delays = [5_000, 15_000, 30_000]
  async function run() {
    const image = await load().catch(() => null)
    if (!active) return
    if (image) publish(image)
    else if (attempt < delays.length) timer = setTimeout(run, delays[attempt++]!)
  }
  void run()
  return () => { active = false; clearTimeout(timer) }
}
