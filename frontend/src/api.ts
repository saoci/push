import { useEffect, useRef, useState } from "react"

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
  receipt: { path: string; equals: boolean | string | number; error_path: string } | null
  http: {
    method: "POST" | "PUT" | "PATCH"
    timeout_seconds: number
    auth?: { kind: "none" | "basic" | "bearer" }
    headers?: { name: string }[]
  } | null
}
export interface SiteInfo {
  name: string
  logo: string
}
export interface Settings {
  persist: boolean
  share: boolean
  share_hours: number
  base_url: string
  retention_days: number
  idempotency_hours: number
  rpm: number
}
export interface Hook {
  id: number
  name: string
  enabled: boolean
  channel_id: number | null
  unavailable_reason: string | null
  fields: Record<string, string | { path: string; optional?: boolean; literal?: boolean; default?: string; join?: string }>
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
  retry_of: string | null
  completed_at: number | null
  duration_ms: number | null
  diagnostic: { code: string | null; hint: string; retry_recommended: boolean } | null
  share_expires_at: number | null
}
export interface History {
  total: number
  items: Message[]
  batches?: Record<string, Counts & { removed: number }>
}
export interface Batch {
  uuid: string
  items: Message[]
  retryable_ids: number[]
  removed: number
  removed_failed: number
}
export interface Counts {
  total: number
  success: number
  failed: number
}
export interface Report {
  replayed: boolean
  persisted: boolean
  queryable: boolean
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

export class ApiError extends Error {
  constructor(message: string, readonly status?: number) {
    super(message)
  }
}

export class UnconfirmedRequest extends ApiError {}

interface RequestOptions {
  token?: string
  idempotencyKey?: string
  signal?: AbortSignal
}

export async function api<T>(
  path: string,
  method = "GET",
  data?: unknown,
  { token, idempotencyKey, signal }: RequestOptions = {},
): Promise<T> {
  const headers = new Headers({ "X-Gateway-Client": "web" })
  if (data !== undefined) headers.set("Content-Type", "application/json")
  if (token) headers.set("Authorization", "Bearer " + token)
  if (idempotencyKey) headers.set("Idempotency-Key", idempotencyKey)
  const response = await fetch("/api/" + path, {
    method,
    headers,
    signal,
    body: JSON.stringify(data),
    cache: "no-store",
  }).catch(() => {
    throw new UnconfirmedRequest("无法连接到 Gateway，请检查服务状态")
  })
  if (response.status === 204 && path !== "send") return undefined as T
  if (response.status === 401 && path !== "session") window.dispatchEvent(new Event("session-ended"))
  const json = await response.json().catch(() => null)
  if (
    response.status === 502 &&
    (path === "send" || path.endsWith("/test")) &&
    Array.isArray(json?.results)
  )
    return json
  if (path === "send" && response.ok && !Array.isArray(json?.results))
    throw new UnconfirmedRequest("未收到有效的投递结果")
  if (!response.ok || !json) {
    const Failure = response.status >= 500 || response.status === 408 ? UnconfirmedRequest : ApiError
    throw new Failure(
      json?.message ||
        (response.status === 413 ? "消息超出长度限制" : "请求失败，HTTP " + response.status),
      response.status,
    )
  }
  return json as T
}

interface PendingRead {
  dirty: boolean
  controller?: AbortController
}

export function useRemote<T>(path: string, revision: number, feed?: number) {
  const [snapshot, setSnapshot] = useState<{ path: string; data: T }>()
  const [error, setError] = useState("")
  const [loading, setLoading] = useState(true)
  const pending = useRef<PendingRead | null>(null)
  // Navigation and explicit refreshes supersede any pre-change response.
  useEffect(() => () => {
    pending.current?.controller?.abort()
    pending.current = null
  }, [path, revision])

  useEffect(() => {
    // While a read is running, coalesce live events into one follow-up.
    // Always surface the completed read, even when events outpace responses.
    if (pending.current) {
      pending.current.dirty = true
      return
    }
    const request: PendingRead = { dirty: false }
    pending.current = request
    async function load() {
      setLoading(true)
      do {
        request.dirty = false
        // A stalled live read must eventually release the queued refresh.
        const controller = feed === undefined ? undefined : new AbortController()
        request.controller = controller
        const timer = controller && window.setTimeout(() => controller.abort(), 30000)
        try {
          const data = await api<T>(path, "GET", undefined, { signal: controller?.signal })
          if (pending.current !== request) return
          setSnapshot({ path, data })
          setError("")
        } catch (err) {
          if (pending.current !== request) return
          setError(controller?.signal.aborted ? "读取超时，请重试" : reason(err))
        } finally {
          window.clearTimeout(timer)
        }
        setLoading(false)
      } while (request.dirty)
      pending.current = null
    }
    void load()
  }, [path, revision, feed])
  return {
    data: snapshot?.path === path ? snapshot.data : undefined,
    error,
    loading: loading || (!error && snapshot?.path !== path),
  }
}
