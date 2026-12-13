// Artwork is generated from the stable template ID, never the rotating tracks.
// Only trusted constants and numeric coordinates enter the local SVG.
const palettes = [
  ['#201336', '#8145bc', '#e3b2fb'],
  ['#121f38', '#2259a5', '#74d5ff'],
  ['#34101e', '#b33450', '#ffb28d'],
  ['#0d302d', '#16816e', '#a8f4bc'],
  ['#35220e', '#b67127', '#ffdb87'],
  ['#211e36', '#525798', '#c5c6fd'],
] as const

export function thematicArtwork(template: string): string {
  let hash = 2166136261
  for (const char of template) hash = Math.imul(hash ^ char.charCodeAt(0), 16777619) >>> 0
  const [dark, middle, light] = palettes[hash % palettes.length]!
  const angle = 20 + hash % 140
  const lines = Array.from({ length: 7 }, (_, index) => {
    const radius = 30 + index * 13
    return `<circle cx="128" cy="128" r="${radius}" fill="none" stroke="${light}" stroke-opacity="${0.13 + index * 0.075}" stroke-width="2"/>`
  }).join('')
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"><defs><linearGradient id="g" x2="1" y2="1"><stop stop-color="${dark}"/><stop offset="1" stop-color="${middle}"/></linearGradient></defs><rect width="256" height="256" fill="url(#g)"/><g transform="rotate(${angle} 128 128)">${lines}<path d="M22 128h212M128 22v212" stroke="${light}" opacity=".28"/><rect x="74" y="74" width="108" height="108" rx="18" fill="${dark}" stroke="${light}" stroke-width="3"/><path d="M108 153v-44l45-10v42M108 153c0 12-25 16-25 4s25-16 25-4m45-12c0 12-25 16-25 4s25-16 25-4" fill="none" stroke="${light}" stroke-width="7" stroke-linecap="round" stroke-linejoin="round"/></g></svg>`
  return `data:image/svg+xml,${encodeURIComponent(svg)}`
}
