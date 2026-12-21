const providers = ['deezer', 'monochrome', 'netease', 'bandcamp', 'khinsider'] as const
const prefixes = { mc: 'monochrome', ne: 'netease', bc: 'bandcamp', kh: 'khinsider' } as const

const numericId = /^[1-9]\d*$/u
const albumPrefix = /^(mc|ne|bc|kh)-a-.+$/u

export function releaseSource(id?: string | null, explicit?: string | null) {
  const named = providers.find(provider => provider === explicit)
  if (named) return named
  if (!id) return
  if (numericId.test(id)) return 'deezer'
  const prefix = albumPrefix.exec(id)?.[1] as keyof typeof prefixes | undefined
  return prefix ? prefixes[prefix] : undefined
}
