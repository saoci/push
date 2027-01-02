import { lazy, Suspense, useEffect, useState } from "react"
import { Button, Collapsible, DropdownMenu as Menu, LayerDialog as Dialog } from "@cloudflare/kumo"
import { ArrowLeft, ArrowsClockwise, Bell, BellSlash, DotsThree, Pause, PencilSimple, Play, Pulse, Trash } from "@phosphor-icons/react"
import { api, reason, useRemote, type Channel, type Report } from "../api"
import { kindLabel, statusLabel, uptime, type Monitor, type MonitorDetail } from "../monitors"
import { Alert, notify, timestamp } from "./Common"
import { ListPanel, SectionPanel } from "./ListControls"
import { ChartLoading, Line, UptimeLoading } from "./Loading"
import { alertLabel } from "./MonitorRules"
import { StatusPageLinks } from "./StatusPages"
import { UptimeBar, useHistoryLength } from "./UptimeBar"

const MonitorChart = lazy(() => import("./MonitorChart"))

function MonitorTarget({ config }: Pick<Monitor, "config">) {
  return <p className="muted">{kindLabel[config.kind]}{config.target && " · " + config.target.split("?")[0]}</p>
}

function MonitorFacts({ data, channels }: { data: Monitor; channels: Channel[] }) {
  const { state, config, next_at } = data
  const heartbeat = config.kind === "heartbeat"
  const maintenance = state.status === "maintenance"
  const channel = channels.find((c) => config.channel_id === null ? c.is_default : c.id === config.channel_id)
  return (
    <dl className="monitor-facts">
      <div><dt>最近检测</dt><dd>{state.last_at ? timestamp(state.last_at) : "暂无记录"}</dd></div>
      <div>
        <dt>{heartbeat ? "最近上报" : "检测耗时"}</dt>
        <dd>{heartbeat ? (state.last_beat ? timestamp(state.last_beat) : "尚未上报") : (state.ms !== null ? state.ms + " ms" : "—")}</dd>
      </div>
      {maintenance && config.maintenance ? (
        <div><dt>维护结束</dt><dd>{timestamp(config.maintenance.end)}</dd></div>
      ) : (
        <div><dt>{heartbeat ? "下次检查" : "下次检测"}</dt><dd>{next_at ? timestamp(next_at) : "已暂停"}</dd></div>
      )}
      <div><dt>{heartbeat ? "上报间隔" : "检测间隔"}</dt><dd>{duration(config.interval)}{heartbeat && " · 允许延迟 " + duration(config.grace)}</dd></div>
      <div><dt>通知通道</dt><dd>{config.channel_id === null && "默认 · "}{channel?.name ?? "不可用"}</dd></div>
      <StatusPageLinks monitor={data} />
      {config.assertion && (
        <div>
          <dt>响应检查</dt>
          <dd>{config.assertion.kind === "json" ? "JSON 字段等于期望值" : config.assertion.negate ? "不含关键词" : "包含关键词"}</dd>
        </div>
      )}
      {config.cert_days > 0 && (
        <div>
          <dt>证书有效期至</dt>
          <dd>{state.cert_expires_at ? timestamp(state.cert_expires_at) : "待检测"} · 提前 {config.cert_days} 天提醒</dd>
        </div>
      )}
      {config.maintenance && !maintenance && config.maintenance.end > Date.now() / 1000 && (
        <div>
          <dt>维护时段</dt>
          <dd>{timestamp(config.maintenance.start)} 至 {timestamp(config.maintenance.end)}</dd>
        </div>
      )}
    </dl>
  )
}

function Availability({ data }: { data?: MonitorDetail }) {
  const periods = [["day", "24 小时"], ["week", "7 天"], ["month", "30 天"]] as const
  return (
    <dl className="monitor-metrics">
      {periods.map(([key, label]) => (
        <div key={key}>
          <dt>{label}可用率</dt>
          <dd>{data ? uptime(data[key]) : <Line width={56} height={20} />}</dd>
        </div>
      ))}
    </dl>
  )
}

function MonitorAxis() {
  const length = useHistoryLength()
  return <div className="monitor-axis muted"><span>近 {length} 天 · UTC</span><span>今天</span></div>
}

function DetailsLoading({ preview, channels }: Pick<Props, "preview" | "channels">) {
  return (
    <div role="status" aria-label="正在加载监控详情" aria-busy="true">
      <div className="pending-sections" inert>
        <ListPanel toolbar={<>{preview ? <h2>{preview.config.name}</h2> : <Line width={128} />}<Line width={92} /></>}>
          <div className="monitor-block">
            {preview ? <MonitorTarget config={preview.config} /> : <Line width="42%" />}
            {preview && <MonitorFacts data={preview} channels={channels} />}
            <Availability />
            <div>
              <UptimeLoading />
              <MonitorAxis />
            </div>
          </div>
        </ListPanel>
        {preview?.config.kind !== "heartbeat" && (
          <SectionPanel title="响应时间" bodyClassName="monitor-block">
            <ChartLoading height={212} />
          </SectionPanel>
        )}
        <SectionPanel title="故障事件" bodyClassName="monitor-block"><Line width={96} /></SectionPanel>
        <SectionPanel title="告警投递" bodyClassName="monitor-block"><Line width={96} /></SectionPanel>
      </div>
    </div>
  )
}

interface Props {
  id: number
  preview?: Monitor
  channels: Channel[]
  revision: number
  feed?: number
  refresh: () => void
  close: () => void
  edit: (monitor: Monitor) => void
  reveal: (key: string) => void
}

type Action = "rotate" | "delete" | "test" | "check" | "pause" | "mute"
const resolution = { recovered: "已恢复", edited: "已修改检测条件", paused: "已暂停监控", maintenance: "已进入维护" }
const delivery: Record<string, string> = {
  success: "已送达", failed: "投递失败", pending: "待处理", queued: "投递中", sending: "发送中", unknown: "结果未知", muted: "已静默",
}

function duration(seconds: number) {
  const n = Math.max(0, seconds)
  if (n < 60) return n + " 秒"
  if (n < 3600) return Math.floor(n / 60) + " 分 " + n % 60 + " 秒"
  if (n < 86400) return Math.floor(n / 3600) + " 小时 " + Math.floor(n / 60) % 60 + " 分"
  return Math.floor(n / 86400) + " 天 " + Math.floor(n / 3600) % 24 + " 小时"
}

function Elapsed({ since }: { since: number }) {
  const [now, tick] = useState(() => Date.now())
  useEffect(() => {
    const id = window.setInterval(() => tick(Date.now()), 1000)
    return () => clearInterval(id)
  }, [])
  return <>{duration(Math.floor(now / 1000) - since)}</>
}

function MonitorHistory({ monitor }: { monitor: MonitorDetail }) {
  const { incidents, alerts, checks } = monitor
  return (
    <>
      <SectionPanel title="故障事件" bodyClassName="monitor-block">
        {!incidents.length && <p className="muted">尚无故障事件</p>}
        <div className="monitor-log">
          {incidents.map((incident, i) => (
            <div key={i}>
              <time>{timestamp(incident.started)}</time>
              <strong>{incident.reason}</strong>
              <span>{incident.resolution ? resolution[incident.resolution] : "持续中"}</span>
              {incident.ended === null
                ? <Elapsed since={incident.started} />
                : <span>{timestamp(incident.ended)} · {duration(incident.ended - incident.started)}</span>}
            </div>
          ))}
        </div>
      </SectionPanel>
      <SectionPanel title="告警投递" bodyClassName="monitor-block">
        {!alerts.length && <p className="muted">暂无告警通知</p>}
        <div className="monitor-log">
          {alerts.map((alert, i) => (
            <div key={i}>
              <time>{timestamp(alert.at)}</time>
              <strong>{alertLabel[alert.kind]}</strong>
              <span>{delivery[alert.status] ?? alert.status}</span>
              <span className="muted">{alert.error ?? alert.batch}</span>
            </div>
          ))}
        </div>
      </SectionPanel>
      {checks.length > 0 && (
        <Collapsible.Root>
          <ListPanel toolbar={
            <h2 className="monitor-history-title">
              <Collapsible.DefaultTrigger>最近 {checks.length} 次检测</Collapsible.DefaultTrigger>
            </h2>
          }>
            <Collapsible.Panel className="monitor-block">
              <div className="monitor-log">
                {[...checks].reverse().map((check, i) => (
                  <div key={i}>
                    <time>{timestamp(check.at)}</time>
                    <span data-monitor-status={check.ok ? "up" : "down"}>{check.ok ? "成功" : "失败"}</span>
                    {check.ms !== null && <span>{check.ms} ms</span>}
                    <span>{check.reason}</span>
                  </div>
                ))}
              </div>
            </Collapsible.Panel>
          </ListPanel>
        </Collapsible.Root>
      )}
    </>
  )
}

export function MonitorDetails({ id, preview, channels, revision, feed, refresh, close, edit, reveal }: Props) {
  const path = "monitors/" + id
  const { data, error, loading } = useRemote<MonitorDetail>(path, revision, feed)
  const [confirm, ask] = useState<"delete" | "rotate">()
  const [busy, pending] = useState<Action>()
  const [problem, report] = useState("")
  const paused = (data ?? preview)?.state.status === "paused"

  async function run(action: Action, hours = 0) {
    if (busy) return
    report("")
    pending(action)
    try {
      switch (action) {
        case "delete":
          await api(path, "DELETE")
          notify("监控已删除")
          close()
          break
        case "rotate":
          reveal((await api<{ key: string }>(path + "/rotate", "POST")).key)
          break
        case "pause":
          await api(path + "/pause", "PUT", { paused: !paused })
          notify(paused ? "已继续监控" : "已暂停监控")
          break
        case "mute": {
          const until = hours ? Math.floor(Date.now() / 1000) + hours * 3600 : 0
          await api(path + "/mute", "PUT", { until })
          notify(until ? "已静默至 " + timestamp(until) : "已取消静默")
          break
        }
        case "check":
          await api(path + "/check", "POST")
          notify("检测已完成")
          break
        case "test": {
          const result = await api<Report>(path + "/test", "POST")
          if (result.success) notify("测试通知已发送")
          else report(result.results.filter((m) => m.status === "failed")
            .map((m) => m.channel + " · " + (m.error ?? "未确认送达")).join("\n") || "未确认送达")
          break
        }
      }
      ask(undefined)
      refresh()
    } catch (e) {
      report(reason(e))
    } finally {
      pending(undefined)
    }
  }
  const back = <Button icon={ArrowLeft} variant="ghost" disabled={!!busy} onClick={close}>返回列表</Button>
  const heartbeat = (data ?? preview)?.config.kind === "heartbeat"
  const maintenance = data?.state.status === "maintenance"
  const disabled = !data || !!busy
  const muted = data?.config.mute_until && data.config.mute_until > Date.now() / 1000 ? data.config.mute_until : null
  const header = (
    <div className="inline-item wrap-items">
      {back}
      <div className="actions wrap-items monitor-detail-actions">
        {!heartbeat && (
          <Button icon={Pulse} disabled={disabled || paused || maintenance} loading={busy === "check"} onClick={() => void run("check")}>
            立即检测
          </Button>
        )}
        <Button icon={paused ? Play : Pause} loading={busy === "pause"} disabled={disabled} onClick={() => void run("pause")}>
          {paused ? "继续监控" : "暂停监控"}
        </Button>
        <Button icon={PencilSimple} disabled={disabled} onClick={() => data && edit(data)}>编辑</Button>
        <Menu>
          <Menu.Trigger render={<Button aria-label="更多操作" shape="square" disabled={disabled} />}>
            <DotsThree size={20} weight="bold" />
          </Menu.Trigger>
          <Menu.Content align="end">
            <Menu.Item icon={Bell} onClick={() => void run("test")}>测试通知</Menu.Item>
            <Menu.Item icon={BellSlash} onClick={() => void run("mute", 1)}>静默 1 小时</Menu.Item>
            <Menu.Item icon={BellSlash} onClick={() => void run("mute", 24)}>静默 24 小时</Menu.Item>
            {muted && <Menu.Item icon={Bell} onClick={() => void run("mute")}>取消静默</Menu.Item>}
            {heartbeat && (
              <Menu.Item icon={ArrowsClockwise} onClick={() => ask("rotate")}>重置心跳地址</Menu.Item>
            )}
            <Menu.Separator />
            <Menu.Item icon={Trash} variant="danger" onClick={() => ask("delete")}>删除监控</Menu.Item>
          </Menu.Content>
        </Menu>
      </div>
    </div>
  )
  if (!data) return (
    <>
      {loading ? header : <div>{back}</div>}
      {loading ? <DetailsLoading preview={preview} channels={channels} /> : <Alert text={error} />}
    </>
  )
  const { state, config } = data
  return (
    <>
      {header}
      <Alert text={error || (!confirm ? problem : "")} />
      <SectionPanel
        title={config.name}
        bodyClassName="monitor-block"
        actions={
          <span data-monitor-status={state.status}>
            {statusLabel[state.status]} · <Elapsed since={state.since} />
          </span>
        }
      >
        <MonitorTarget config={config} />
        {muted && (
          <div className="monitor-silence inline-item wrap-items">
            <BellSlash size={17} />
            <span>告警已静默至 {timestamp(muted)}</span>
            <Button size="sm" disabled={!!busy} loading={busy === "mute"} onClick={() => void run("mute")}>
              取消静默
            </Button>
          </div>
        )}
        {state.streak > 0 ? (
          <p className="monitor-retry" role="status">
            {state.reason
              ? state.reason + " · 连续失败 " + state.streak + " / " + config.failures + " 次，等待确认故障"
              : "连续成功 " + state.streak + " / " + config.recoveries + " 次，等待确认恢复"}
          </p>
        ) : state.reason && <Alert text={state.reason} />}
        <MonitorFacts data={data} channels={channels} />
        <Availability data={data} />
        <div>
          <UptimeBar name={config.name} days={data.days} />
          <MonitorAxis />
        </div>
      </SectionPanel>
      {!heartbeat && (
        <SectionPanel title="响应时间" bodyClassName="monitor-block">
          {data.checks.length > 1 ? (
            <Suspense fallback={<ChartLoading height={212} />}><MonitorChart checks={data.checks} /></Suspense>
          ) : <p className="muted">至少完成两次检测后显示响应时间趋势。</p>}
        </SectionPanel>
      )}
      <MonitorHistory monitor={data} />
      <Dialog.Alert open={!!confirm} onOpenChange={(v) => {
        if (!v) {
          ask(undefined)
          report("")
        }
      }} dismissDisabled={!!busy}>
        <Dialog.Content size="sm" closeLabel="关闭">
          <Dialog.Title>{confirm === "rotate" ? "重置心跳地址" : "删除监控"}</Dialog.Title>
          <Dialog.Body>
            <p className="problem">
              {confirm === "rotate"
                ? "「" + config.name + "」的原心跳地址将立即失效，请及时更新上报脚本。"
                : "将删除「" + config.name + "」及其检测记录、故障事件和监控统计。此操作无法撤销。"}
            </p>
            <Alert text={problem} />
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action variant="destructive" loading={!!busy} onClick={() => confirm && void run(confirm)}>
              {confirm === "rotate" ? "重置" : "删除"}
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Alert>
    </>
  )
}
