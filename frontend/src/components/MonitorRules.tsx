import { useState } from "react"
import { Button, Input, Select, Textarea } from "@cloudflare/kumo"
import { api, reason } from "../api"
import type { MonitorConfig, MonitorDetail } from "../monitors"
import { Alert, Disclosure, timestamp } from "./Common"

const checks = {
  status: "仅检查 HTTP 2xx",
  contains: "包含关键词",
  excludes: "不含关键词",
  json: "JSON 字段等于",
}
type Check = keyof typeof checks
type Props = { config?: MonitorConfig }

function expectedValue(value: string) {
  let parsed: unknown
  try {
    parsed = JSON.parse(value)
  } catch {
    throw new Error('请填写 JSON 期望值，例如 "ok"、true 或 0')
  }
  if (typeof parsed === "string") {
    if (new TextEncoder().encode(parsed).length > 128)
      throw new Error("期望字符串不能超过 128 个 UTF-8 字节")
  } else if (typeof parsed === "number") {
    if (!Number.isFinite(parsed) || (Number.isInteger(parsed) && !Number.isSafeInteger(parsed)))
      throw new Error("期望数字超出可精确表示的范围")
  } else if (typeof parsed !== "boolean") {
    throw new Error("期望值只支持字符串、布尔值或数字")
  }
  return parsed
}

function localTime(seconds?: number | null) {
  return seconds ? timestamp(seconds).replace(" ", "T") : ""
}

export function monitorRules(fields: FormData) {
  const raw = (key: string) => String(fields.get(key) ?? "")
  const check = raw("assertion")
  let assertion: MonitorConfig["assertion"] = null
  if (check === "json") {
    const path = raw("path").trim()
    if (!path) throw new Error("请填写 JSON 字段路径")
    assertion = { kind: "json", path, equals: expectedValue(raw("equals")) }
  } else if (check === "contains" || check === "excludes") {
    const text = raw("keyword")
    if (!text || [...text].length > 512) throw new Error("关键词应为 1 至 512 个字符")
    assertion = { kind: "keyword", text, negate: check === "excludes" }
  }
  const cert_days = Number(raw("cert_days"))
  if (cert_days && !/^https:\/\//i.test(raw("target").trim()))
    throw new Error("证书提醒需要 HTTPS 地址，不需要提醒时请将天数设为 0")

  // datetime-local carries a wall clock reading in this browser's timezone.
  function seconds(key: string) {
    const value = raw(key)
    if (!value) return null
    const time = new Date(value).getTime() / 1000
    if (!Number.isInteger(time) || time <= 0 || time > 253402300799)
      throw new Error("请检查维护与静默时间")
    return time
  }
  const start = seconds("maintenance_start")
  const end = seconds("maintenance_end")
  if ((start || end) && (!start || !end || start >= end))
    throw new Error("请填写完整的维护时段，结束时间应晚于开始时间")
  const mute_until = seconds("mute_until")
  if (mute_until && mute_until <= Date.now() / 1000)
    throw new Error("静默结束时间应晚于当前时间，清空可取消静默")
  return {
    assertion,
    cert_days,
    maintenance: start && end ? { start, end } : null,
    mute_until,
    alert_title: raw("alert_title"),
    alert_content: raw("alert_content"),
  }
}

export function ResponseRules({ config }: Props) {
  const rule = config?.assertion
  const [check, setCheck] = useState<Check>(
    rule?.kind === "keyword" ? (rule.negate ? "excludes" : "contains") : rule?.kind ?? "status",
  )
  return (
    <Disclosure title="响应检查与证书" keepMounted>
      <div className="fields">
        <Select<Check>
          label="检查方式"
          name="assertion"
          value={check}
          items={checks}
          onValueChange={(v) => v && setCheck(v)}
        />
        {check !== "status" && <p className="muted">仅在 HTTP 2xx 时检查正文，超过 1 MiB 视为失败。</p>}
        {(check === "contains" || check === "excludes") && (
          <Textarea
            name="keyword"
            label="关键词"
            rows={2}
            required
            defaultValue={rule?.kind === "keyword" ? rule.text : ""}
            description="按原文匹配，区分大小写，最多 512 个字符。"
          />
        )}
        {check === "json" && (
          <>
            <div className="form-pair">
              <Input name="path" label="字段路径" required placeholder="data.status" defaultValue={rule?.kind === "json" ? rule.path : ""} />
              <Input name="equals" label="期望值" required placeholder='"ok"' defaultValue={rule?.kind === "json" ? JSON.stringify(rule.equals) : ""} />
            </div>
            <p className="muted">按 JSON 类型比较。字符串需加双引号，如 "ok"。布尔值和数字可填 true、false 或 0。</p>
          </>
        )}
        <Input
          type="number"
          name="cert_days"
          label="证书到期提前提醒（天）"
          min={0}
          max={365}
          required
          defaultValue={config?.cert_days ?? 0}
          description="仅适用于 HTTPS。填 0 关闭提醒，最多提前 365 天。"
        />
      </div>
    </Disclosure>
  )
}

export function ScheduleRules({ config }: Props) {
  return (
    <Disclosure title="维护与静默" keepMounted>
      <div className="fields">
        <div className="form-pair">
          <Input type="datetime-local" name="maintenance_start" label="开始维护" step={1} defaultValue={localTime(config?.maintenance?.start)} />
          <Input type="datetime-local" name="maintenance_end" label="结束维护" step={1} defaultValue={localTime(config?.maintenance?.end)} />
        </div>
        <p className="muted">按本地时间设置一次维护。期间暂停检测，结束后自动恢复。清空两个时间可取消维护。</p>
        <Input
          type="datetime-local"
          name="mute_until"
          label="告警静默至"
          step={1}
          defaultValue={localTime(config?.mute_until)}
          description="静默期间照常检测并记录故障，暂不发送告警。清空可取消静默。"
        />
      </div>
    </Disclosure>
  )
}

export const alertLabel = { down: "故障告警", reminder: "重复提醒", recovery: "恢复通知", certificate: "证书到期提醒" }
type EventKind = MonitorDetail["alerts"][number]["kind"]
type Preview = { title: string; content: string }

function revealPreview(node: HTMLDivElement | null) {
  node?.scrollIntoView?.({ block: "nearest" })
}

export function NotificationTemplate({ config, name }: Props & { name: string }) {
  const [kind, setKind] = useState<EventKind>("down")
  const [title, setTitle] = useState(config?.alert_title ?? "")
  const [content, setContent] = useState(config?.alert_content ?? "")
  const [busy, setBusy] = useState(false)
  const [result, show] = useState<{ request: string; preview?: Preview; error?: string }>()
  const payload = { name: name.trim() || "示例服务", alert_title: title, alert_content: content, kind }
  const request = JSON.stringify(payload)
  const preview = result?.request === request ? result.preview : undefined

  async function renderPreview() {
    if (busy) return
    setBusy(true)
    show(undefined)
    try {
      show({ request, preview: await api<Preview>("monitors/preview", "POST", payload) })
    } catch (e) {
      show({ request, error: reason(e) })
    } finally {
      setBusy(false)
    }
  }

  return (
    <Disclosure title="通知模板" keepMounted>
      <div className="fields">
        <Input
          label="通知标题"
          name="alert_title"
          value={title}
          maxLength={200}
          placeholder="$name $event"
          onChange={(e) => setTitle(e.target.value)}
        />
        <Textarea
          label="通知正文"
          name="alert_content"
          maxLength={12000}
          rows={3}
          value={content}
          placeholder="$time · $reason"
          onChange={(e) => setContent(e.target.value)}
          description="使用纯文本，留空采用默认内容。$$ 表示一个美元符号。"
        />
        <p className="muted monitor-vars">
          <code>$name</code> 名称、<code>$event</code> 事件、<code>$reason</code> 原因、
          <code>$time</code> 时间、<code>$duration</code> 持续时间、<code>$latency</code> 耗时、
          <code>$expires</code> 证书到期时间
        </p>
        <div className="monitor-preview-actions">
          <Select<EventKind> label="预览事件" value={kind} items={alertLabel} onValueChange={(v) => v && setKind(v)} />
          <Button type="button" loading={busy} onClick={() => void renderPreview()}>预览通知</Button>
        </div>
        {result?.request === request && result.error && (
          <div ref={revealPreview}><Alert text={result.error} /></div>
        )}
        {preview && (
          <div className="monitor-preview" role="status" ref={revealPreview}>
            <strong>{preview.title}</strong>
            <p className="body-text">{preview.content}</p>
          </div>
        )}
      </div>
    </Disclosure>
  )
}
