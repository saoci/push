import { useState } from "react"
import { Button, Input } from "@cloudflare/kumo"
import { api, reason, type Message } from "../api"
import { Alert, timestamp } from "./Common"
import { CopyValue } from "./Secrets"

interface Props {
  item: Message
  defaultHours: number
  refresh: (value: Message) => void
}

export function ShareLifetime({ value, change, description }: {
  value: string
  change: (value: string) => void
  description: string
}) {
  return (
    <Input
      label="新链接有效期（小时）"
      type="number"
      name="share_hours"
      required
      min={0}
      max={87600}
      value={value}
      onChange={(e) => change(e.target.value)}
      description={description}
    />
  )
}

export function Sharing({ item, defaultHours, refresh }: Props) {
  const [action, prepare] = useState<"replace" | "revoke">()
  const [hours, setHours] = useState(String(defaultHours))
  const [error, report] = useState("")
  const [busy, working] = useState(false)
  const url = item.share_url
  const expiry = item.share_expires_at
  const revoke = action === "revoke"

  async function save() {
    if (!action || busy) return
    const amount = Number(hours)
    if (!revoke && (!hours.trim() || !Number.isInteger(amount) || amount < 0 || amount > 87600))
      return report("请输入 0 至 87600 的整数")
    working(true)
    report("")
    try {
      const path = "messages/" + item.id + "/share"
      if (revoke) {
        await api(path, "DELETE")
        refresh({ ...item, share_url: null, share_expires_at: null })
      } else {
        refresh(await api<Message>(path, "PUT", { hours: amount }))
      }
      prepare(undefined)
    } catch (e) {
      report(reason(e))
    } finally {
      working(false)
    }
  }

  return (
    <div className="fields share-controls">
      {url && <CopyValue key={url} label="分享链接" value={url} />}
      {(url || expiry) && (
        <p className="muted">{!url ? "分享链接已过期" : expiry ? timestamp(expiry) + " 到期" : "长期有效"}</p>
      )}
      {action ? (
        <>
          {!revoke && (
            <ShareLifetime
              value={hours}
              change={setHours}
              description="0 表示长期有效。持有链接的人可以查看这条消息。"
            />
          )}
          {url && <p>确认后原链接立即失效。</p>}
          <div className="inline-item wrap-items">
            <Button disabled={busy} onClick={() => { prepare(undefined); report("") }}>取消</Button>
            <Button variant={revoke ? "destructive" : "primary"} loading={busy} onClick={() => void save()}>
              {revoke ? "确认撤销" : "确认生成"}
            </Button>
          </div>
          <Alert text={error} />
        </>
      ) : (
        <div className="inline-item wrap-items">
          {item.status === "queued" ? (
            <span className="muted">消息正在排队，开始投递后可生成新链接。</span>
          ) : (
            <Button onClick={() => prepare("replace")}>{url ? "重新生成链接" : "生成分享链接"}</Button>
          )}
          {url && <Button variant="ghost" onClick={() => prepare("revoke")}>撤销分享</Button>}
        </div>
      )}
    </div>
  )
}
