/** "14:32", with the day in front when it wasn't today: when a chat message was sent. */
export function messageTime(at: number, now = Date.now()): string {
  const d = new Date(at)
  const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
  if (d.toDateString() === new Date(now).toDateString()) return time
  const year = d.getFullYear() === new Date(now).getFullYear() ? undefined : 'numeric'
  return `${d.toLocaleDateString([], { day: 'numeric', month: 'short', year })}, ${time}`
}

/** "now", "4m", "2h", "3d", "5w": how long ago, as short as a chat app's history shows it. */
export function ago(then: number, now: number): string {
  const s = Math.max(0, Math.floor((now - then) / 1000))
  if (s < 60) return 'now'
  if (s < 3600) return `${Math.floor(s / 60)}m`
  if (s < 86400) return `${Math.floor(s / 3600)}h`
  if (s < 7 * 86400) return `${Math.floor(s / 86400)}d`
  return `${Math.floor(s / (7 * 86400))}w`
}
