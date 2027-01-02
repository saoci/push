import { lazy, Suspense, useEffect, useState } from "react"
import { Button, DropdownMenu as Menu, LayerCard, LayerDialog as Dialog } from "@cloudflare/kumo"
import { ArrowLeft, ArrowsClockwise, Bell, BellSlash, DotsThree, Pause, PencilSimple, Play, Pulse, Trash } from "@phosphor-icons/react"
import { api, reason, useRemote, type Channel, type Report } from "../api"
import { kindLabel, statusLabel, uptime, type Monitor, type MonitorDetail } from "../monitors"
import { Alert, Disclosure, notify, timestamp } from "./Common"
import { ChartLoading, PanelLoading } from "./Loading"
import { alertLabel } from "./MonitorRules"
import { StatusPageLinks } from "./StatusPages"
import { UptimeBar, useHistoryLength } from "./UptimeBar"

const MonitorChart = lazy(() => import("./MonitorChart"))

interface Props {
  id: number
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
      <LayerCard className="monitor-block">
        <h2>故障事件</h2>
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
      </LayerCard>
      <LayerCard className="monitor-block">
        <h2>告警投递</h2>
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
      </LayerCard>
      {checks.length > 0 && (
        <LayerCard className="monitor-block">
          <Disclosure title={"最近 " + checks.length + " 次检测"}>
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
          </Disclosure>
        </LayerCard>
      )}
    </>
  )
}

export function MonitorDetails({ id, channels, revision, feed, refresh, close, edit, reveal }: Props) {
  const path = "monitors/" + id
  const { data, error, loading } = useRemote<MonitorDetail>(path, revision, feed)
  const [confirm, ask] = useState<"delete" | "rotate">()
  const [busy, pending] = useState<Action>()
  const [problem, report] = useState("")
  const length = useHistoryLength()
  const paused = data?.state.status === "paused"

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
  if (!data) return (
    <>
      <div>{back}</div>
      {loading ? <PanelLoading label="正在加载监控详情" /> : <Alert text={error} />}
    </>
  )
  const { state, config, next_at } = data
  const heartbeat = config.kind === "heartbeat"
  const maintenance = state.status === "maintenance"
  const muted = config.mute_until && config.mute_until > Date.now() / 1000 ? config.mute_until : null
  const channel = channels.find((c) => config.channel_id === null ? c.is_default : c.id === config.channel_id)
  return (
    <>
      <div className="inline-item wrap-items">
        {back}
        <div className="actions wrap-items">
          {!heartbeat && (
            <Button icon={Pulse} disabled={!!busy || paused || maintenance} loading={busy === "check"} onClick={() => void run("check")}>
              立即检测
            </Button>
          )}
          <Button icon={paused ? Play : Pause} loading={busy === "pause"} disabled={!!busy} onClick={() => void run("pause")}>
            {paused ? "继续监控" : "暂停监控"}
          </Button>
          <Button icon={PencilSimple} disabled={!!busy} onClick={() => edit(data)}>编辑</Button>
          <Menu>
            <Menu.Trigger render={<Button aria-label="更多操作" shape="square" disabled={!!busy} />}>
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
      <Alert text={error || (!confirm ? problem : "")} />
      <LayerCard className="monitor-block">
        <div>
          <div className="inline-item wrap-items">
            <h2>{config.name}</h2>
            <span data-monitor-status={state.status}>
              {statusLabel[state.status]} · <Elapsed since={state.since} />
            </span>
          </div>
          <p className="muted">{kindLabel[config.kind]}{config.target && " · " + config.target.split("?")[0]}</p>
        </div>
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
        <dl className="monitor-metrics">
          <div><dt>24 小时可用率</dt><dd>{uptime(data.day)}</dd></div>
          <div><dt>7 天可用率</dt><dd>{uptime(data.week)}</dd></div>
          <div><dt>30 天可用率</dt><dd>{uptime(data.month)}</dd></div>
        </dl>
        <div>
          <UptimeBar name={config.name} days={data.days} />
          <div className="monitor-axis muted"><span>近 {length} 天 · UTC</span><span>今天</span></div>
        </div>
      </LayerCard>
      {!heartbeat && (
        <LayerCard className="monitor-block">
          <h2>响应时间</h2>
          {data.checks.length > 1 ? (
            <Suspense fallback={<ChartLoading />}><MonitorChart checks={data.checks} /></Suspense>
          ) : <p className="muted">至少完成两次检测后显示响应时间趋势。</p>}
        </LayerCard>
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
