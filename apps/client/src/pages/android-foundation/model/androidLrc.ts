const offsetPattern = /^\s*\[offset:([+-]?\d+)\]/im
const newlinePattern = /\r?\n/
const stampPattern = /\[(\d{1,4}):(\d{1,2})(?:\.(\d{1,3}))?\]/g
export interface AndroidLrcLine { time: number | null, text: string }
/** Stable original timestamps, including multiple stamps on one line. */
export function androidLrc(text: string, synced: boolean): AndroidLrcLine[] {
  const lines: AndroidLrcLine[] = []
  const offset = Number(text.match(offsetPattern)?.[1] ?? 0)
  const adjust = Number.isSafeInteger(offset) ? Math.min(600000,Math.max(-600000,offset)) : 0
  for (const raw of text.split(newlinePattern)) {
    if (!synced) { if (raw.trim()) lines.push({time:null,text:raw});continue }
    const stamps = [...raw.matchAll(stampPattern)]
    const value = raw.replace(stampPattern,'').trim()
    if (!value)continue
    for (const match of stamps) {
      const seconds=Number(match[2]);if(seconds>=60)continue
      const ms=Number((match[3]??'0').padEnd(3,'0'))
      lines.push({time:Math.max(0,Number(match[1])*60000+seconds*1000+ms+adjust),text:value})
    }
  }
  return lines.sort((a,b)=>(a.time??0)-(b.time??0))
}
export function androidCurrentLine(lines: AndroidLrcLine[], position: number, offset: number) {
  let result=-1
  for(let i=0;i<lines.length;i++) {
    const line=lines[i]
    if(line?.time===null || line===undefined)continue
    if(line.time+offset>position)break
    result=i
  }
  return result
}
