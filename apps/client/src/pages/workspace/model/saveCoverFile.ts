export async function saveCoverFile(event: Event, save: (cover: string) => boolean, current: () => boolean) {
  const input = event.target as HTMLInputElement
  const file = input.files?.[0]
  if (!file) return
  const url = URL.createObjectURL(file)
  try {
    if (!['image/jpeg', 'image/png', 'image/webp'].includes(file.type) || file.size > 20 * 1024 * 1024) throw new Error('Invalid image')
    const image = new window.Image()
    image.src = url
    await image.decode()
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = 512
    const size = Math.min(image.naturalWidth, image.naturalHeight)
    const context = canvas.getContext('2d')
    if (!context || !size) throw new Error('Invalid image')
    context.drawImage(image, (image.naturalWidth - size) / 2, (image.naturalHeight - size) / 2, size, size, 0, 0, 512, 512)
    if (current() && !save(canvas.toDataURL('image/webp', 0.8))) throw new Error('Storage unavailable')
    return current()
  } finally {
    URL.revokeObjectURL(url)
    input.value = ''
  }
}
