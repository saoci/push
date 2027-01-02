import { type ReactNode, useState } from "react"
import { Input, LayerDialog as Dialog, Select, Switch } from "@cloudflare/kumo"
import { api, reason, type Channel } from "../api"
import type { DialogVisibility } from "../hooks/useDialogState"
import { kindLabel, type Monitor, type MonitorConfig, type MonitorKind } from "../monitors"
import { Alert, ChannelName, Disclosure } from "./Common"
import { SectionPanel } from "./ListControls"
import { NewMonitorActions, PublicMonitorHint, httpTargetHint } from "./PageControls"
import { monitorRules, NotificationTemplate, ResponseRules, ScheduleRules } from "./MonitorRules"

interface Props {
  monitor?: Monitor
  channels: Channel[]
  visibility?: DialogVisibility
  close: () => void
  saved: (key: string | null) => void
}

function MonitorSection({ title, editing, children }: { title: string; editing: boolean; children: ReactNode }) {
  if (editing) return children
  return <SectionPanel title={title} bodyClassName="guide-panel fields">{children}</SectionPanel>
}

export function MonitorForm({ monitor, channels, visibility, close, saved }: Props) {
  // Keep the version paired with the values the editor opened, even during live updates.
  const [cfg] = useState(monitor?.config)
  const [name, setName] = useState(cfg?.name ?? "")
  const [kind, choose] = useState<MonitorKind>(cfg?.kind ?? "http")
  const [channel, select] = useState(String(cfg?.channel_id ?? "default"))
  const [recovery, setRecovery] = useState(cfg?.recovery ?? true)
  const [publish, setPublish] = useState(!!cfg?.public_name)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState("")
  const heartbeat = kind === "heartbeat"
  const primary = channels.find((c) => c.is_default)
  const usable = (ch: Channel) => ch.enabled && ch.members.every((m) => channels.some((c) => c.id === m.id && c.enabled))
  const selected = channel === "default" ? primary : channels.find((c) => c.id === Number(channel))

  async function submit(form: HTMLFormElement) {
    if (busy) return
    const fields = new FormData(form)
    const value = (key: string) => String(fields.get(key) ?? "").trim()
    const number = (key: string, fallback: number) => Number(fields.get(key) ?? fallback)
    let rules
    try {
      rules = monitorRules(fields)
    } catch (e) {
      return setError(reason(e))
    }
    const config: MonitorConfig = {
      ...rules,
      kind,
      name: value("name"),
      target: value("target"),
      interval: number("interval", 60),
      timeout: number("timeout", 10),
      grace: number("grace", 0),
      retry: number("retry", 20),
      failures: number("failures", 3),
      recoveries: number("recoveries", 2),
      recovery,
      repeat: number("repeat", 0),
      channel_id: channel === "default" ? null : Number(channel),
      public_name: publish ? value("public_name") : "",
    }
    if (publish && !config.public_name) return setError("请填写公开名称")
    if (config.repeat > 0 && config.repeat < 60) return setError("重复提醒间隔至少 60 秒，关闭请填 0")
    setBusy(true)
    setError("")
    try {
      const result = await api<{ key: string | null }>(
        monitor ? "monitors/" + monitor.id : "monitors",
        monitor ? "PUT" : "POST",
        cfg ? { ...config, revision: cfg.revision } : config,
      )
      saved(result.key)
    } catch (e) {
      setError(reason(e))
      setBusy(false)
    }
  }

  const form = (
    <form
      id="monitor"
      className={monitor ? "fields" : "monitor-create"}
      onSubmit={(e) => {
        e.preventDefault()
        void submit(e.currentTarget)
      }}
    >
      <MonitorSection title="检测设置" editing={!!monitor}>
        <div className="form-pair">
          <Input
            label="监控名称"
            name="name"
            maxLength={80}
            required
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="例如，个人博客"
          />
          <Select<MonitorKind>
            label="检测类型"
            items={kindLabel}
            value={kind}
            disabled={!!monitor}
            onValueChange={(v) => v && choose(v)}
          />
        </div>
        {!heartbeat && (
          <Input
            key={kind}
            label={kind === "http" ? "检测地址" : "主机和端口"}
            type={kind === "http" ? "url" : "text"}
            name="target"
            required
            maxLength={2048}
            placeholder={kind === "http" ? "https://example.com/health" : "example.com:443"}
            description={kind === "http" ? httpTargetHint : "成功建立 TCP 连接即视为正常。"}
            defaultValue={cfg?.target}
          />
        )}
        {kind === "http" && <ResponseRules config={cfg} />}
        <div className="form-pair" key={heartbeat ? "beat" : "probe"}>
          <Input
            label={heartbeat ? "上报间隔（秒）" : "检测间隔（秒）"}
            name="interval"
            type="number"
            min={10}
            max={2678400}
            defaultValue={cfg?.interval ?? (heartbeat ? 86400 : 60)}
            required
          />
          {heartbeat ? (
            <Input label="允许延迟（秒）" name="grace" type="number" min={0} max={604800} defaultValue={cfg?.grace ?? 3600} required />
          ) : (
            <Input label="超时时间（秒）" name="timeout" type="number" min={1} max={60} defaultValue={cfg?.timeout ?? 10} required />
          )}
        </div>
        {heartbeat && (
          <p className="muted">
            {monitor ? "编辑不会更换心跳地址。" : "创建后请复制心跳地址，任务成功时向它发送 POST 请求。"}
            超过上报间隔和允许延迟即告警，下次上报立即恢复。
          </p>
        )}
      </MonitorSection>
      <MonitorSection title="通知与维护" editing={!!monitor}>
        <Select<string>
          label="通知通道"
          value={channel}
          items={{
            default: { label: "跟随默认通道（" + (primary?.name ?? "未设置") + "）", disabled: !primary || !usable(primary) },
            ...Object.fromEntries(channels.map((c) => [String(c.id), {
              label: <ChannelName kind={c.kind} name={c.name + (usable(c) ? "" : "（不可用）")} />,
              disabled: !usable(c),
            }])),
          }}
          onValueChange={(v) => v && select(v)}
        />
        {(!selected || !usable(selected)) && <Alert text="当前通道或群组不可用，请重新选择。" />}
        <Disclosure title={heartbeat ? "通知设置" : "故障判定和通知设置"} keepMounted>
          <div className="fields">
            {!heartbeat && (
              <div className="form-pair">
                <Input name="failures" label="连续失败几次告警" type="number" required min={1} max={10} defaultValue={cfg?.failures ?? 3} />
                <Input name="recoveries" label="连续成功几次恢复" type="number" required min={1} max={10} defaultValue={cfg?.recoveries ?? 2} />
                <Input name="retry" label="重试间隔（秒）" type="number" required min={5} max={3600} defaultValue={cfg?.retry ?? 20} />
              </div>
            )}
            <Input
              name="repeat"
              label="重复提醒间隔（秒）"
              type="number"
              required
              min={0}
              max={2678400}
              defaultValue={cfg?.repeat ?? 0}
              description="0 表示关闭，最短 60 秒。填 1800 可在故障持续期间每半小时提醒一次。"
            />
            <Switch label="恢复时通知" checked={recovery} onCheckedChange={setRecovery} />
          </div>
        </Disclosure>
        <ScheduleRules config={cfg} />
        <NotificationTemplate config={cfg} name={name} />
      </MonitorSection>
      <MonitorSection title="公开设置" editing={!!monitor}>
        <Switch label="在默认状态页公开" checked={publish} onCheckedChange={setPublish} />
        <p className="muted">
          <PublicMonitorHint />
          {monitor?.status_pages?.some((p) => p.slug && p.published) && "此服务也在其他页面公开。"}
        </p>
        {publish && (
          <Input
            name="public_name"
            label="公开名称"
            placeholder="例如，网站服务"
            required
            maxLength={80}
            defaultValue={cfg?.public_name}
            description="任何人都能查看这个名称、检测类型、状态和历史统计。请勿填入私有地址或密钥。"
          />
        )}
      </MonitorSection>
      {monitor && <Alert text={error} />}
    </form>
  )
  const disabled = !selected || !usable(selected)
  if (!monitor) return (
    <>
      <NewMonitorActions close={close} busy={busy} disabled={disabled} />
      <Alert text={error} />
      {form}
    </>
  )

  return (
    <Dialog.Root {...(visibility ?? { open: true })} onOpenChange={(open) => !open && close()} dismissDisabled={busy}>
      <Dialog.Content size="lg" closeLabel="关闭">
        <Dialog.Title>编辑监控</Dialog.Title>
        <Dialog.Body>{form}</Dialog.Body>
        <Dialog.Actions dismissLabel="取消">
          <Dialog.Action type="submit" form="monitor" loading={busy} disabled={disabled}>
            保存
          </Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
