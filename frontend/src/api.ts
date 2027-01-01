import { useEffect, useState } from "react"

export type Kind =
  | "inbox"
  | "telegram"
  | "feishu"
  | "wecom"
  | "dingtalk"
  | "discord"
  | "bark"
  | "webhook"
  | "smtp"
  | "wechat_test"
  | "wecom_app"
  | "feishu_app"
  | "onebot"
  | "tencent_alarm"
  | "websocket"
  | "group"

export interface Member {
  id: number
  to: string
}
export interface Config {
  server: string
  port: number
  tls: string
  username: string
  from: string
  app_id: string
  agent_id: string
  template_id: string
  region: string
  client: string
  template: Record<string, unknown> | null
}
export interface Settings {
  persist: boolean
  share: boolean
  base_url: string
  retention_days: number
  rpm: number
}
export interface Hook {
  id: number
  name: string
  enabled: boolean
  channel_id: number
  fields: Record<string, string>
  template: Record<string, unknown>
  created_at: number
}
export interface Channel {
  id: number
  name: string
  kind: Kind
  enabled: boolean
  is_default: boolean
  note: string
  created_at: number | null
  has_token: boolean
  signed: boolean
  members: Member[]
  config: Config
}
export function needsInbox(ch: Channel, channels: Channel[]) {
  return (
    ch.kind === "inbox" ||
    ch.members.some((m) => channels.some((c) => c.id === m.id && c.kind === "inbox"))
  )
}
export type Status = "success" | "pending" | "failed" | "queued"
export interface Message extends Content {
  id: number
  channel_id: number
  channel: string
  kind: Kind
  uuid: string
  share_url: string | null
  created_at: number
  status: Status
  error: string | null
  failure_kind: "rejected" | "unknown" | "partial" | null
  retry_uuid: string | null
}
export interface History {
  total: number
  items: Message[]
}
export interface Counts {
  total: number
  success: number
  failed: number
}
export interface Report {
  success: boolean
  uuid: string
  results: Message[]
}
export interface Session {
  version: string
}
export interface LoginMethods {
  github: boolean
  token_login: boolean
  login?: string
  user_id?: string
  origin?: string
}

export async function startGithub(credentials?: { client_id: string; client_secret: string }) {
  const path = credentials ? "settings/github" : "auth/github"
  const { url } = await api<{ url: string }>(path, "POST", { origin: location.origin, ...credentials })
  location.assign(url)
}

export type Format = "raw" | "markdown" | "code"
export interface Content {
  title: string
  content: string
  description: string
  render_mode: Format
  to: string
  url: string
}
export interface Draft extends Content {
  channels: string[]
}

export function reason(error: unknown) {
  return error instanceof Error ? error.message : "请求失败，请稍后重试"
}

export async function api<T>(path: string, method = "GET", data?: unknown, token?: string): Promise<T> {
  const headers = new Headers({ "X-Push-Client": "web" })
  if (data !== undefined) headers.set("Content-Type", "application/json")
  if (token) headers.set("Authorization", "Bearer " + token)
  const response = await fetch("/api/" + path, {
    method,
    headers,
    body: JSON.stringify(data),
    cache: "no-store",
  }).catch(() => {
    throw new Error("无法连接到 Push，请检查服务状态")
  })
  if (response.status === 204) return undefined as T
  if (response.status === 401 && path !== "session") window.dispatchEvent(new Event("session-ended"))
  const json = await response.json().catch(() => null)
  if (
    response.status === 502 &&
    (path === "send" || path.endsWith("/test")) &&
    Array.isArray(json?.results)
  )
    return json
  if (!response.ok || !json) {
    throw new Error(
      json?.message ||
        (response.status === 413 ? "消息超出长度限制" : "请求失败，HTTP " + response.status),
    )
  }
  return json as T
}

export function useRemote<T>(path: string, revision: number) {
  const [snapshot, setSnapshot] = useState<{ path: string; data: T }>()
  const [error, setError] = useState("")
  const [loading, setLoading] = useState(true)
  useEffect(() => {
    let active = true
    setLoading(true)
    api<T>(path)
      .then((result) => {
        if (!active) return
        setSnapshot({ path, data: result })
        setError("")
      })
      .catch((err) => {
        if (active) setError(reason(err))
      })
      .finally(() => {
        if (active) setLoading(false)
      })
    return () => {
      active = false
    }
  }, [path, revision])
  return {
    data: snapshot?.path === path ? snapshot.data : undefined,
    error,
    loading: loading || (!error && snapshot?.path !== path),
  }
}
