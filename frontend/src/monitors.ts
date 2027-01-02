export type MonitorKind = "http" | "tcp" | "heartbeat"
export type MonitorStatus = "unknown" | "up" | "down" | "paused" | "maintenance"
export type Counts = [successes: number, total: number]
export type Day = [start: number, successes: number, total: number]

export interface MonitorConfig {
  name: string
  public_name: string
  kind: MonitorKind
  target: string
  interval: number
  timeout: number
  retry: number
  failures: number
  recoveries: number
  grace: number
  repeat: number
  recovery: boolean
  channel_id: number | null
  assertion: { kind: "keyword"; text: string; negate: boolean } | { kind: "json"; path: string; equals: string | boolean | number } | null
  cert_days: number
  maintenance: { start: number; end: number } | null
  mute_until: number | null
  alert_title: string
  alert_content: string
}

export interface Monitor {
  id: number
  config: MonitorConfig & { revision: string }
  status_pages?: { slug: string; title: string; published: boolean; name: string }[]
  state: {
    status: MonitorStatus
    since: number
    last_at: number | null
    last_beat: number | null
    ms: number | null
    reason: string | null
    streak: number
    cert_expires_at: number | null
  }
  next_at: number | null
  day: Counts
  days: Day[]
}

export interface MonitorDetail extends Monitor {
  week: Counts
  month: Counts
  checks: { at: number; ok: boolean; ms: number | null; reason: string | null }[]
  incidents: { started: number; ended: number | null; reason: string; resolution: "recovered" | "paused" | "edited" | "maintenance" | null }[]
  alerts: { at: number; kind: "recovery" | "down" | "reminder" | "certificate"; batch: string | null; status: string; error: string | null }[]
}

export interface PublicMonitor {
  group?: string
  name: string
  kind: MonitorKind
  status: MonitorStatus
  day: Counts
  days: Day[]
}

export const statusLabel = { up: "正常", down: "故障", paused: "已暂停", maintenance: "维护中", unknown: "待检测" }
export const kindLabel = { http: "HTTP / HTTPS", tcp: "TCP 端口", heartbeat: "心跳监控" }
export const uptimePercent = ([successes, total]: Counts) => total ? 100 * successes / total : NaN
export const uptime = (counts: Counts) => counts[1] ? uptimePercent(counts).toFixed(2) + "%" : "—"
