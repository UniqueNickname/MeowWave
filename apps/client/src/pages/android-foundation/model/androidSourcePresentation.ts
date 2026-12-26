import type { AndroidAudioSource, AndroidAudioSourceSettings } from '../../../shared/platform'

const names: Record<AndroidAudioSource,string> = {
  monochrome: 'Monochrome',
  flacora: 'Flacora',
  bandcamp: 'Bandcamp',
  netease: 'NetEase Cloud Music',
  hitmos_fm: 'Hitmos FM',
  soundcloud: 'SoundCloud',
  youtube: 'YouTube',
}
export function androidSourceName(source: AndroidAudioSource) {
  return names[source]
}
export function moveAndroidSource(settings: AndroidAudioSourceSettings, source: AndroidAudioSource, index: number): AndroidAudioSourceSettings {
  const order = [...settings.order]
  const current = order.indexOf(source)
  if (current < 0 || !Number.isInteger(index) || index < 0 || index >= order.length || index === current) return settings
  order.splice(current,1)
  order.splice(index,0,source)
  return {...settings,order,enabled:order.filter(id=>settings.enabled.includes(id))}
}
