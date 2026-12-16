// Blocking operations can suspend command dispatch without inspecting the DOM.
const blockers = new Set<symbol>()

export function setPlaybackBlocked(owner: symbol, blocked: boolean) {
  if (blocked) blockers.add(owner)
  else blockers.delete(owner)
}

export function isPlaybackBlocked() {
  return blockers.size > 0
}
