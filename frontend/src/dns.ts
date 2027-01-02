import type { Channel } from "./api"

export interface DnsProvider {
  key: string
  name: string
  note: string
  fields: { key: string; label: string; optional: boolean; secret: boolean; choices: [string, string][] }[]
  types: string[]
  min_ttl: number
  auto_ttl: boolean
  status: boolean
  remark: boolean
  proxy: boolean
  weight: boolean
  scope: "record" | "rrset" | "zone"
}

export interface DnsAccount {
  id: number
  name: string
  provider: string
  config: Record<string, string>
  notify: boolean
  channel_id: number | null
  selection?: string[] | null
  watch: boolean
  revision: number
  synced_at: number | null
  error: string
}

export interface DnsZone {
  id: number
  account_id: number
  name: string
  group: string
  remark?: string
  manual_dates?: boolean
  registered_at?: number | null
  expires_at?: number | null
  checked_at?: number | null
  rdap_pending?: boolean
  rdap_error?: string
  expiry_notify?: boolean
  count: number | null
  synced_at: number | null
  revision: number
}

export interface DnsIndex {
  providers: DnsProvider[]
  accounts: DnsAccount[]
  zones: DnsZone[]
  allow_local: boolean
}

export interface DnsRecord {
  id: string
  name: string
  type: string
  value: string
  ttl: number
  priority: number | null
  weight: number | null
  enabled: boolean
  proxied: boolean
  line: string
  remark: string
  readonly: boolean
}

export interface DnsListing {
  records: DnsRecord[]
  version: string
  lines: { id: string; name: string }[]
  min_ttl: number
  synced_at: number
  stale: boolean
  error: string
}

export interface DnsRecordPage extends DnsListing {
  account_id: number
  account_revision: number
  zone_name: string
  capabilities: DnsProvider
}

export interface DnsDiff {
  before: DnsRecord | null
  after: DnsRecord | null
}

export const eventLabels = {
  create: "添加", update: "修改", delete: "删除", batch: "批量变更",
  external: "外部变更", sync: "同步", verify: "验证", account: "账号设置", zone: "域名设置", expiry: "域名到期提醒",
}
export const resultLabels = {
  success: "已确认", failed: "失败", unknown: "结果未知", partial: "部分完成", pending: "处理中",
}
export const noticeLabels = {
  off: "未发送", pending: "待发送", queued: "排队中", sending: "发送中",
  success: "已送达", failed: "发送失败", unknown: "结果未知",
}

export interface DnsResult {
  id: number
  status: keyof typeof resultLabels
  error: string
  completed: number
  total: number
}

export interface DnsEvent extends DnsResult {
  account_id: number
  account: string
  provider: string
  zone: string
  action: keyof typeof eventLabels
  at: number
  expires_at?: number | null
  details: DnsDiff[]
  notification: keyof typeof noticeLabels
  notify_error: string
  batch: string | null
}

export const perPage = 20
export const changeLimit = 50

export function channelReady(channel: Channel | undefined, channels: Channel[]) {
  return channel?.enabled && channel.members.every((m) => channels.some((c) => c.id === m.id && c.enabled))
}

export function channelLabel(account: DnsAccount, channels: Channel[]) {
  if (!account.notify) return "已关闭"
  const useDefault = account.channel_id === null
  const selected = channels.find((c) => useDefault ? c.is_default : c.id === account.channel_id)
  if (!channelReady(selected, channels)) return useDefault ? "默认通道不可用" : "通道不可用"
  return useDefault ? "默认通道" : selected?.name
}

export function accountOptions(accounts: DnsAccount[]) {
  return [
    { value: "all", label: "全部账号" },
    ...accounts.map((a) => ({ value: String(a.id), label: a.name })),
  ]
}

export function matches(search: string, ...values: string[]) {
  const query = search.trim().toLowerCase()
  return !query || values.some((s) => s.toLowerCase().includes(query))
}

export function isAddress(value: string, type: string) {
  if (type === "A") {
    const parts = value.split(".")
    return parts.length === 4 && parts.every((s) => /^(0|[1-9]\d{0,2})$/.test(s) && Number(s) <= 255)
  }
  if (type !== "AAAA" || !/^[0-9a-f:.]+$/i.test(value) || !value.includes(":")) return false
  try {
    return new URL("https://[" + value + "]").hostname.startsWith("[")
  } catch {
    return false
  }
}

export const recordLabels = {
  name: "主机记录", type: "记录类型", value: "记录值", ttl: "TTL", priority: "MX 优先级",
  line: "线路", weight: "权重", enabled: "状态", proxied: "代理", remark: "备注",
}
export const recordFields = Object.keys(recordLabels) as (keyof typeof recordLabels)[]
export function changed({ before, after }: DnsDiff) {
  return recordFields.some((field) => before?.[field] !== after?.[field])
}
export function operation({ before, after }: DnsDiff) {
  if (!after) return { action: "delete", id: before!.id }
  return { action: before ? "update" : "create", record: after }
}
export interface DnsDomain extends DnsZone {
  account: DnsAccount
  provider: DnsProvider
  display: string
  label: string
}

// A domain name may occur under several credentials, or in multiple Route 53
// hosted zones for one credential. Only the local zone ID is unique.
export function domains(index: DnsIndex): DnsDomain[] {
  const accounts = new Map(index.accounts.map((a) => [a.id, a]))
  const providers = new Map(index.providers.map((p) => [p.key, p]))
  const counts = new Map<string, number>()
  const key = (z: DnsZone) => z.account_id + "/" + z.name
  for (const zone of index.zones) counts.set(key(zone), (counts.get(key(zone)) ?? 0) + 1)
  return index.zones.map((zone) => {
    const account = accounts.get(zone.account_id)!
    const suffix = counts.get(key(zone))! > 1 ? " #" + zone.id : ""
    const display = zone.name + suffix
    return { ...zone, account, provider: providers.get(account.provider)!, display, label: display + " · " + account.name }
  })
}
