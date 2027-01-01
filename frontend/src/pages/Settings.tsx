import { useState } from "react"
import { Button, Checkbox, Input, LayerCard, LayerDialog as Dialog } from "@cloudflare/kumo"
import { api, reason, useRemote, type Channel, type Settings as Preferences } from "../api"
import { Alert } from "../components/Common"
import { GithubSettings } from "../components/GithubSettings"
import { PanelLoading } from "../components/Loading"
import { OneTimeKey } from "../components/Secrets"
import { ShareLifetime } from "../components/Sharing"
import { TokenManager } from "../components/TokenManager"
import { Backup } from "../components/Backup"

interface Props {
  channels: Channel[]
  revision: number
  refresh: () => void
  preferences: ReturnType<typeof useRemote<Preferences>>
  needsHistory: boolean
}

export default function Settings({ channels, revision, refresh, preferences, needsHistory }: Props) {
  const { data, error, loading } = preferences
  const [changes, change] = useState<Partial<Preferences>>({})
  const [problem, setError] = useState("")
  const [saved, done] = useState(false)
  const [busy, working] = useState(false)
  const [confirm, ask] = useState(false)
  const [pending, prepare] = useState<Preferences>()
  const [hours, setHours] = useState<string>()
  if (!data) return loading ? <PanelLoading label="正在加载设置" /> : <Alert text={error} />
  const cfg = { ...data, ...changes }
  function update(v: Partial<Preferences>) {
    change((prev) => ({ ...prev, ...v }))
    done(false)
    setError("")
  }
  async function submit(next: Preferences) {
    working(true)
    setError("")
    done(false)
    try {
      const value = await api<Preferences>("settings", "PUT", next)
      change(value)
      setHours(undefined)
      done(true)
      refresh()
      ask(false)
    } catch (e) {
      setError(reason(e))
    } finally {
      working(false)
    }
  }
  function check(form: HTMLFormElement) {
    const fields = new FormData(form)
    const lifetime = String(fields.get("share_hours") ?? "").trim()
    if (cfg.share && !lifetime) return setError("请填写分享有效期，长期有效请填 0")
    const next = {
      ...cfg,
      share_hours: cfg.share ? Number(lifetime) : cfg.share_hours,
      retention_days: Number(fields.get("days")),
      rpm: Number(fields.get("rpm")),
      idempotency_hours: Number(fields.get("idempotency_hours")),
    }
    if (
      next.retention_days > 0 &&
      (!data?.retention_days || next.retention_days < data.retention_days)
    ) {
      prepare(next)
      ask(true)
    } else void submit(next)
  }
  return (
    <>
      <LayerCard className="guide-panel">
        <PushToken revision={revision} refresh={refresh} />
      </LayerCard>
      <TokenManager channels={channels} />
      <GithubSettings revision={revision} refresh={refresh} />
      <LayerCard className="guide-panel">
        <h2>消息与存储</h2>
        <form
          className="fields settings"
          onSubmit={(e) => {
            e.preventDefault()
            check(e.currentTarget)
          }}
          onChange={() => done(false)}
        >
          <Checkbox
            label="保存消息记录"
            checked={cfg.persist}
            disabled={cfg.persist && needsHistory}
            onCheckedChange={(v) => update({ persist: v, share: v && cfg.share })}
          />
          <p className="muted">
            {needsHistory && cfg.persist
              ? "默认通道使用本地收件箱。要关闭记录保存，请先在「推送通道」设置不含收件箱的默认通道。"
              : "关闭后保留已有记录，新消息只能同步外发，无法使用本地收件箱、队列、幂等键和状态查询。"}
          </p>
          <Checkbox
            label="允许通过分享链接查看消息"
            checked={cfg.share}
            disabled={!cfg.persist}
            onCheckedChange={(v) => update({ share: v, base_url: cfg.base_url || location.origin })}
          />
          <p className="muted">
            开启后，新消息会生成持有链接即可访问的详情页。关闭或更改服务地址将撤销此前的全部链接。
          </p>
          {cfg.share && (
            <Input
              label="服务地址"
              type="url"
              placeholder={location.origin}
              required
              maxLength={512}
              value={cfg.base_url}
              onChange={(e) => update({ base_url: e.target.value })}
            />
          )}
          {cfg.share && (
            <ShareLifetime
              value={hours ?? String(cfg.share_hours)}
              change={(value) => {
                setHours(value)
                setError("")
              }}
              description="0 表示长期有效。已有链接可在消息详情中单独撤销或重新生成。"
            />
          )}
          <div className="form-pair">
            <Input
              type="number"
              required
              name="days"
              label="记录保留天数"
              min={0}
              max={3650}
              defaultValue={data.retention_days}
              description="0 为永久保留。按整天清理已完成的消息，不影响排队和投递中的任务。"
            />
            <Input
              type="number"
              required
              name="rpm"
              label="每分钟推送请求上限"
              min={1}
              max={60000}
              defaultValue={data.rpm}
              description="按来源 IP 和凭证分别限流。使用反向代理时请配置 TRUSTED_PROXIES。"
            />
          </div>
          <Input
            type="number"
            required
            name="idempotency_hours"
            label="幂等键有效期（小时）"
            min={1}
            max={168}
            defaultValue={data.idempotency_hours}
            description="可设 1 至 168 小时。开启记录后，同一凭证可使用 Idempotency-Key 防止重复投递。修改仅影响新键。"
          />
          <Alert text={error || (!confirm ? problem : "")} />
          <div className="inline-item">
            <Button variant="primary" type="submit" loading={busy}>
              保存设置
            </Button>
            {saved && (
              <span role="status" className="muted">
                已保存
              </span>
            )}
          </div>
        </form>
      </LayerCard>
      <Backup refresh={refresh} />
      <Dialog.Alert open={confirm} onOpenChange={ask} dismissDisabled={busy}>
        <Dialog.Content size="sm" closeLabel="关闭">
          <Dialog.Title>缩短记录保留时间</Dialog.Title>
          <Dialog.Body>
            <p>保存后将立即删除超过 {pending?.retention_days} 天的已完成记录，无法恢复。</p>
            <Alert text={problem} />
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action
              variant="destructive"
              loading={busy}
              onClick={() => pending && void submit(pending)}
            >
              保存并清理
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Alert>
    </>
  )
}

function PushToken({ revision, refresh }: { revision: number; refresh: () => void }) {
  const { data, loading, error } = useRemote<{ enabled: boolean }>("push-token", revision)
  const [token, reveal] = useState("")
  const [action, ask] = useState<"重新生成" | "撤销">()
  const [busy, working] = useState(false)
  const [problem, report] = useState("")

  async function apply() {
    working(true)
    report("")
    try {
      if (action === "撤销") {
        await api("push-token", "DELETE")
      } else {
        const bytes = crypto.getRandomValues(new Uint8Array(32))
        const key = "push_" + Array.from(bytes, (n) => n.toString(16).padStart(2, "0")).join("")
        await api("push-token", "PUT", { token: key })
        reveal(key)
      }
      ask(undefined)
      refresh()
    } catch (e) {
      report(reason(e))
    } finally {
      working(false)
    }
  }

  return (
    <>
      <h2>全局推送令牌</h2>
      <p className="muted">
        在浏览器中生成 PUSH_TOKEN，用于向任意已启用的通道发送消息。令牌只显示一次。
      </p>
      <div className="inline-item wrap-items">
        {data?.enabled ? (
          <>
            <Button onClick={() => ask("重新生成")}>重新生成</Button>
            <Button variant="destructive" onClick={() => ask("撤销")}>撤销令牌</Button>
          </>
        ) : (
          <Button variant="primary" loading={loading || busy} disabled={!data} onClick={() => void apply()}>
            生成推送令牌
          </Button>
        )}
      </div>
      <Alert text={error || (!action ? problem : "")} />
      <Dialog.Alert open={!!action} onOpenChange={(open) => {
        if (!open) { ask(undefined); report("") }
      }} dismissDisabled={busy}>
        <Dialog.Content size="sm" closeLabel="关闭">
          <Dialog.Title>{action}全局推送令牌</Dialog.Title>
          <Dialog.Body>
            <p>原令牌将立即失效，使用它的脚本将无法继续推送。独立通道令牌不受影响。</p>
            <Alert text={problem} />
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action variant="destructive" loading={busy} onClick={() => void apply()}>
              确认{action}
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Alert>
      <OneTimeKey label="全局推送令牌" value={token} close={() => reveal("")} />
    </>
  )
}
