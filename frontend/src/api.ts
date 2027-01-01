import { useEffect, useState } from "react"

export type Kind =
  "inbox" | "telegram" | "feishu" | "wecom" | "dingtalk" | "discord" | "bark" | "webhook"
export interface Channel {
  id: number
  name: string
  kind: Kind
  enabled: boolean
  is_default: boolean
}
export type Status = "success" | "pending" | "failed"
export interface Message {
  id: number
  channel_id: number
  channel: string
  kind: Kind
  title: string
  content: string
  created_at: number
  status: Status
  error: string | null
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
  results: Message[]
}
export interface Session {
  version: string
}
export interface Draft {
  channels: string[]
  title: string
  content: string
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
  if (response.status === 502 && path === "send" && Array.isArray(json?.results)) return json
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
