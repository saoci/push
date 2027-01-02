import { useCallback, useState } from "react"
import { Button, Empty, Input, LayerCard, Link } from "@cloudflare/kumo"
import { ArrowSquareOut, BellSlash, CaretRight, Plus, Pulse } from "@phosphor-icons/react"
import { useRemote, type Channel } from "../api"
import { Alert, notify } from "../components/Common"
import { PanelLoading } from "../components/Loading"
import { MonitorDetails } from "../components/MonitorDetails"
import { MonitorForm } from "../components/MonitorForm"
import { OneTimeKey } from "../components/Secrets"
import { StatusPageIndicator, StatusPages } from "../components/StatusPages"
import { UptimeBar, useHistoryLength } from "../components/UptimeBar"
import { useLive } from "../hooks/useLive"
import { statusLabel, uptime, type Monitor, type MonitorStatus } from "../monitors"
import "../monitors.css"

interface Props {
  channels: Channel[]
  revision: number
  messageFeed: number
  refresh: () => void
}

const filters = { all: "全部", ...statusLabel }
type Filter = MonitorStatus | "all"

function heartbeatInterval(seconds: number) {
  if (seconds % 86400 === 0) return seconds / 86400 + " 天"
  if (seconds % 3600 === 0) return seconds / 3600 + " 小时"
  if (seconds % 60 === 0) return seconds / 60 + " 分钟"
  return seconds + " 秒"
}

interface ListProps {
  items: Monitor[]
  hidden: boolean
  inspect: (id: number) => void
  add: () => void
  manage: () => void
}

function MonitorList({ items, hidden, inspect, add, manage }: ListProps) {
  const [search, find] = useState("")
  const [filter, choose] = useState<Filter>("all")
  const length = useHistoryLength()
  if (hidden) return null
  const query = search.trim().toLowerCase()
  const visible = items.filter(({ config, state, status_pages }) =>
    (filter === "all" || state.status === filter) &&
    [config.name, config.public_name, config.target, ...(status_pages ?? []).map((p) => p.name)]
      .some((v) => v.toLowerCase().includes(query)),
  )
  const count = (status: MonitorStatus) => items.filter((m) => m.state.status === status).length
  const total = items.reduce((n, m) => n + m.day[1], 0)
  const successes = items.reduce((n, m) => n + m.day[0], 0)
  return (
    <LayerCard className="monitor-panel">
      <LayerCard.Secondary className="panel-head wrap-items">
        <h2>监控列表</h2>
        <div className="inline-item wrap-items">
          <Link variant="plain" className="inline-item" href="/status" target="_blank" rel="noopener noreferrer">
            公开状态页 <ArrowSquareOut size={16} />
          </Link>
          <Button onClick={manage}>管理状态页</Button>
          <Button variant="primary" icon={Plus} onClick={add}>添加监控</Button>
        </div>
      </LayerCard.Secondary>
      <LayerCard.Primary className="flush">
        {items.length ? (
          <>
            <dl className="monitor-metrics">
              {(["up", "down", "paused"] as const).map((s) => (
                <div key={s}>
                  <dt>{s === "up" ? "运行正常" : statusLabel[s]}</dt>
                  <dd>{count(s)}</dd>
                </div>
              ))}
              <div>
                <dt>24 小时可用率</dt>
                <dd>{uptime([successes, total])}</dd>
              </div>
            </dl>
            <div className="monitor-filters">
              <div className="inline-item wrap-items" role="group" aria-label="筛选监控状态">
                {(Object.keys(filters) as Filter[]).map((key) => (
                  <Button
                    key={key}
                    size="sm"
                    variant={key === filter ? "secondary" : "ghost"}
                    aria-pressed={key === filter}
                    onClick={() => choose(key)}
                  >
                    {filters[key]}{(key === "unknown" || key === "maintenance") && count(key) > 0 && " " + count(key)}
                  </Button>
                ))}
              </div>
              <Input
                aria-label="搜索监控"
                type="search"
                placeholder="搜索监控名称或地址"
                value={search}
                onChange={(e) => find(e.target.value)}
              />
            </div>
            {visible.length === 0 && <Empty size="sm" title="没有匹配的监控" />}
            {visible.map((monitor) => {
              const { id, config, state, day, days } = monitor
              return (
                <div className="monitor-row" key={id}>
                  <Button variant="ghost" className="monitor-name" onClick={() => inspect(id)} aria-label={config.name}>
                    <span className="inline-item">
                      <span className="dot" data-monitor-status={state.status} title={statusLabel[state.status]} />
                      <strong className="truncate-text">{config.name}</strong>
                      <StatusPageIndicator monitor={monitor} />
                      {!!config.mute_until && config.mute_until > Date.now() / 1000 && (
                        <BellSlash size={15} aria-label="告警已静默" className="monitor-retry" />
                      )}
                    </span>
                    <span className="muted truncate-text">
                      {config.kind === "heartbeat" ? "心跳 · 每 " + heartbeatInterval(config.interval) : config.target.split("?")[0]}
                    </span>
                  </Button>
                  <UptimeBar days={days} name={config.name} />
                  <div className="monitor-result" data-monitor-status={state.status}>
                    {statusLabel[state.status]}
                    {state.streak > 0 ? (
                      <span className="monitor-retry">确认中</span>
                    ) : state.status !== "maintenance" && state.ms !== null && (
                      <span className="muted">{state.ms} ms</span>
                    )}
                  </div>
                  <span className="monitor-rate" title="24 小时可用率">{uptime(day)}</span>
                  <CaretRight className="muted" aria-hidden />
                </div>
              )
            })}
            <p className="monitor-footnote muted">
              色条显示近 {length} 天的检测结果（UTC），灰色表示无记录。可用率按成功次数占全部检测次数的比例计算。
            </p>
          </>
        ) : (
          <Empty
            size="sm"
            icon={<Pulse size={28} />}
            title="暂无监控"
            description="添加网站、TCP 端口或心跳任务，发生故障和恢复时会通过选定的通道通知你。"
          />
        )}
      </LayerCard.Primary>
    </LayerCard>
  )
}

export default function Monitors({ channels, revision, messageFeed, refresh }: Props) {
  const [feed, update] = useState(0)
  useLive(useCallback(() => update((n) => n + 1), []), "/api/monitors/stream")
  const [current, inspect] = useState<number>()
  const [managing, manage] = useState(false)
  const [editing, edit] = useState<Monitor | "new">()
  const [secret, reveal] = useState("")
  const { data, error, loading } = useRemote<Monitor[]>("monitors", revision, feed)

  function open(id?: number) {
    inspect(id)
    window.scrollTo(0, 0)
  }

  if (loading && !data) return <PanelLoading label="正在加载监控" />
  return (
    <>
      <Alert text={error} />
      {data && (
        <MonitorList
          items={data}
          hidden={current !== undefined || managing}
          inspect={open}
          add={() => edit("new")}
          manage={() => manage(true)}
        />
      )}
      {managing && data && (
        <StatusPages monitors={data} revision={revision} feed={feed} refresh={refresh} close={() => manage(false)} />
      )}
      {current !== undefined && (
        <MonitorDetails
          id={current}
          channels={channels}
          revision={revision}
          feed={feed + messageFeed}
          refresh={refresh}
          close={() => open()}
          edit={edit}
          reveal={reveal}
        />
      )}
      {editing && (
        <MonitorForm
          monitor={editing === "new" ? undefined : editing}
          channels={channels}
          close={() => edit(undefined)}
          saved={(key) => {
            if (key) reveal(key)
            else notify(editing === "new" ? "监控已创建" : "监控已保存")
            edit(undefined)
            refresh()
          }}
        />
      )}
      <OneTimeKey
        label="心跳地址"
        value={secret ? location.origin + "/heartbeat/" + secret : ""}
        close={() => reveal("")}
      />
    </>
  )
}
