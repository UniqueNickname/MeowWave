export type ContextMenuPlacement = 'start' | 'end' | 'side'

export function contextMenuPosition(anchor: DOMRect, width: number, height: number, placement: ContextMenuPlacement) {
  const margin = 16
  const clamp = (value: number, room: number) => Math.max(margin, Math.min(value, room - margin))
  const below = anchor.bottom + (placement === 'start' ? 12 : 9)
  const above = anchor.top - height - 9
  const side = placement === 'side'
  const left = side ? (anchor.left - width - 14 >= margin ? anchor.left - width - 14 : anchor.right + 14)
    : placement === 'start' ? anchor.left : anchor.right + 2 - width
  const top = side ? anchor.top + anchor.height / 2 - 70
    : below + height > window.innerHeight - margin && above >= margin ? above : below
  return { left: clamp(left, window.innerWidth - width), top: clamp(top, window.innerHeight - height) }
}

export function contextMenuArtwork(anchor?: Element | null) {
  const context = anchor?.closest('[data-track-row], [data-collection-header], [data-player-bar]')
  const image = context?.querySelector<HTMLImageElement>('img')
  return image?.complete && image.naturalWidth ? image.currentSrc || image.src : undefined
}

export function desktopContextMenu() {
  return document.documentElement.hasAttribute('data-ambient-desktop') && window.matchMedia?.('(width > 46rem)').matches === true
}
