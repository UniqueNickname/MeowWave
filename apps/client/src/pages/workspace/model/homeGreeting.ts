export function homeGreetingKey(date: Date) {
  const hour = date.getHours()
  if (hour >= 5 && hour < 12) return 'homeGoodMorning'
  if (hour >= 12 && hour < 18) return 'homeGoodAfternoon'
  if (hour >= 18 && hour < 23) return 'homeGoodEvening'
  return 'homeGoodNight'
}
