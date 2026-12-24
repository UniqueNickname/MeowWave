import qrcode from 'qrcode-generator'

/** QR is generated entirely on-device, with four clear modules on all sides. */
export function pairingQrPath(payload: string) {
  const qr = qrcode(0, 'M')
  qr.addData(payload, 'Byte')
  qr.make()
  const count = qr.getModuleCount()
  const runs: string[] = []
  for (let row = 0; row < count; row++) {
    let col = 0
    while (col < count) {
      if (!qr.isDark(row, col)) { col++; continue }
      const start = col
      while (col < count && qr.isDark(row, col)) col++
      const width = col - start
      runs.push(`M${start + 4} ${row + 4}h${width}v1h-${width}z`)
    }
  }
  return { viewBox: `0 0 ${count + 8} ${count + 8}`, path: runs.join('') }
}
