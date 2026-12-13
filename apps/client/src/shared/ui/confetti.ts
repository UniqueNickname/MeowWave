const colors = ['#7de2a0', '#24b47e', '#f8cb67', '#ed7fa5', '#8caaff', '#b69cff']
const duration = 2600
const particleCount = 140
let active: (() => void) | undefined

interface Particle {
  x: number
  y: number
  vx: number
  vy: number
  angle: number
  spin: number
  size: number
  color: string
  round: boolean
}

function random(min: number, max: number) {
  return min + Math.random() * (max - min)
}

function createParticles(width: number, height: number): Particle[] {
  return Array.from({ length: particleCount }, (_, index) => {
    const left = index % 2 === 0
    return {
      x: width * (left ? 0.18 : 0.82),
      y: height * 0.75,
      vx: random(80, 410) * (left ? 1 : -1),
      vy: random(-720, -310),
      angle: random(0, Math.PI * 2),
      spin: random(-10, 10),
      size: random(4, 9),
      color: colors[index % colors.length]!,
      round: index % 4 === 0,
    }
  })
}

/** A temporary full-window celebration layer, independent of page navigation. */
export function launchConfetti() {
  if (window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) return
  active?.()

  const canvas = document.createElement('canvas')
  const context = canvas.getContext('2d')
  if (!context) return

  canvas.setAttribute('aria-hidden', 'true')
  canvas.dataset.uiConfetti = ''
  Object.assign(canvas.style, {
    position: 'fixed',
    inset: '0',
    width: '100%',
    height: '100%',
    pointerEvents: 'none',
    zIndex: '2147483647',
  })
  document.body.append(canvas)

  let width = 0
  let height = 0
  function resize() {
    width = window.innerWidth
    height = window.innerHeight
    const ratio = Math.min(window.devicePixelRatio || 1, 2)
    canvas.width = Math.round(width * ratio)
    canvas.height = Math.round(height * ratio)
    context!.setTransform(ratio, 0, 0, ratio, 0, 0)
  }
  resize()
  window.addEventListener('resize', resize)
  const particles = createParticles(width, height)
  const start = performance.now()
  let previous = start
  let frame = 0

  function cleanup() {
    window.cancelAnimationFrame(frame)
    window.removeEventListener('resize', resize)
    canvas.remove()
    if (active === cleanup) active = undefined
  }

  function draw(now: number) {
    const elapsed = now - start
    if (elapsed >= duration) {
      cleanup()
      return
    }

    const delta = Math.min((now - previous) / 1000, 0.05)
    previous = now
    context!.clearRect(0, 0, width, height)
    context!.globalAlpha = Math.min(1, (duration - elapsed) / 500)
    for (const particle of particles) {
      particle.vy += 650 * delta
      particle.vx *= Math.exp(-0.7 * delta)
      particle.x += particle.vx * delta
      particle.y += particle.vy * delta
      particle.angle += particle.spin * delta

      context!.save()
      context!.translate(particle.x, particle.y)
      context!.rotate(particle.angle)
      context!.fillStyle = particle.color
      if (particle.round) {
        context!.beginPath()
        context!.arc(0, 0, particle.size / 2, 0, Math.PI * 2)
        context!.fill()
      } else {
        context!.scale(1, Math.cos(particle.angle * 1.4))
        context!.fillRect(-particle.size / 2, -particle.size, particle.size, particle.size * 1.8)
      }
      context!.restore()
    }
    frame = window.requestAnimationFrame(draw)
  }

  active = cleanup
  frame = window.requestAnimationFrame(draw)
}
