import { useState } from "react"
import { Button, Checkbox, Input, LayerCard, LayerDialog as Dialog } from "@cloudflare/kumo"
import { api, reason, useRemote, type Settings as Preferences } from "../api"
import { Alert } from "../components/Common"
import { PanelLoading } from "../components/Loading"

export default function Settings({ revision, refresh }: { revision: number; refresh: () => void }) {
  const { data, error, loading } = useRemote<Preferences>("settings", revision)
  const [changes, change] = useState<Partial<Preferences>>({})
  const [problem, setError] = useState("")
  const [saved, done] = useState(false)
  const [busy, working] = useState(false)
  const [confirm, ask] = useState(false)
  const [pending, prepare] = useState<Preferences>()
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
    const next = { ...cfg, retention_days: Number(fields.get("days")), rpm: Number(fields.get("rpm")) }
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
            onCheckedChange={(v) => update({ persist: v, share: v && cfg.share })}
          />
          <p className="muted">
            关闭后，已有记录仍保留。新消息只能同步投递到外部通道，无法使用本地收件箱、队列和状态查询。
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
              description="直接来源 IP 的请求上限，反向代理后的请求共享代理地址的配额。"
            />
          </div>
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
