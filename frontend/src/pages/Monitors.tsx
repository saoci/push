import { memo, useCallback, useEffect, useMemo, useState } from "react"
import { Button, Empty, Input, LayerCard, Link, Pagination } from "@cloudflare/kumo"
import { ArrowSquareOut, BellSlash, CaretRight, Pulse } from "@phosphor-icons/react"
import type { Channel } from "../api"
import { useDialogState } from "../hooks/useDialogState"
import { Alert, notify } from "../components/Common"
import { PageLoading } from "../components/PageLoading"
import { MonitorDetails } from "../components/MonitorDetails"
import { MonitorForm } from "../components/MonitorForm"
import { OneTimeKey } from "../components/Secrets"
import { StatusPageIndicator } from "../components/StatusPages"
import { MonitorMetrics, MonitorFootnote } from "../components/MonitorMetrics"
import { UptimeBar } from "../components/UptimeBar"
import { useMonitors } from "../hooks/useMonitors"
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
const pageSize = 20

function summarize(items: Monitor[], filter: Filter, query: string) {
  const counts: Record<MonitorStatus, number> = { up: 0, down: 0, paused: 0, maintenance: 0, unknown: 0 }
  const visible: Monitor[] = []
  let successes = 0
  let total = 0
  const matches = (value: string) => value.toLowerCase().includes(query)
  for (const monitor of items) {
    const { config, state, day, status_pages } = monitor
    counts[state.status]++
    successes += day[0]
    total += day[1]
    if (filter !== "all" && state.status !== filter) continue
    if (
      !query || matches(config.name) || matches(config.public_name) || matches(config.target) ||
      status_pages?.some((page) => matches(page.name))
    ) {
      visible.push(monitor)
    }
  }
  return { counts, successes, total, visible }
}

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
}

const MonitorList = memo(function MonitorList({ items, hidden, inspect }: ListProps) {
  const [search, find] = useState("")
  const [filter, choose] = useState<Filter>("all")
  const [requestedPage, setPage] = useState(1)
  const query = search.trim().toLowerCase()
  const summary = useMemo(() => hidden ? null : summarize(items, filter, query), [hidden, items, filter, query])
  const pages = Math.max(1, Math.ceil((summary?.visible.length ?? 0) / pageSize))
  const page = Math.min(requestedPage, pages)
  useEffect(() => {
    // Remember a live page reduction, but not a temporarily hidden list.
    if (!hidden && page !== requestedPage) setPage(page)
  }, [hidden, page, requestedPage])
  if (!summary) return null
  const { visible, counts } = summary
  return (
    <LayerCard className="monitor-panel">
      <LayerCard.Secondary className="panel-head wrap-items">
        <h2>监控列表</h2>
        <Link href="/status" variant="current" className="inline-item" target="_blank" rel="noopener noreferrer">
          公开状态页 <ArrowSquareOut size={16} />
        </Link>
      </LayerCard.Secondary>
      <LayerCard.Primary className="flush">
        {items.length ? (
          <>
            <MonitorMetrics summary={summary} />
            <div className="monitor-filters">
              <div className="inline-item wrap-items" role="group" aria-label="筛选监控状态">
                {(Object.keys(filters) as Filter[]).map((key) => (
                  <Button
                    key={key}
                    size="sm"
                    variant={key === filter ? "secondary" : "ghost"}
                    aria-pressed={key === filter}
                    onClick={() => {
                      if (filter !== key) setPage(1)
                      choose(key)
                    }}
                  >
                    {filters[key]}{(key === "unknown" || key === "maintenance") && counts[key] > 0 && " " + counts[key]}
                  </Button>
                ))}
              </div>
              <Input
                aria-label="搜索监控"
                type="search"
                placeholder="搜索监控名称或地址"
                value={search}
                onChange={(e) => {
                  find(e.target.value)
                  setPage(1)
                }}
              />
            </div>
            {pages > 1 && (
              <Pagination
                className="pagination" page={page} setPage={setPage} perPage={pageSize} totalCount={visible.length}
                labels={{
                  navigation: "监控分页", firstPage: "第一页", previousPage: "上一页",
                  nextPage: "下一页", lastPage: "最后一页", pageNumber: "页码",
                }}
              >
                <Pagination.Info>{() => <>共 {visible.length} 项 · 第 {page} / {pages} 页</>}</Pagination.Info>
                <Pagination.Controls />
              </Pagination>
            )}
            {visible.length === 0 && <Empty className="panel-empty" size="sm" title="没有匹配的监控" />}
            {visible.slice((page - 1) * pageSize, page * pageSize).map((monitor) => {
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
            <MonitorFootnote />
          </>
        ) : (
          <Empty
            className="panel-empty"
            size="sm"
            icon={<Pulse size={28} />}
            title="暂无监控"
            description="添加网站、TCP 端口或心跳任务，发生故障和恢复时会通过选定的通道通知你。"
          />
        )}
      </LayerCard.Primary>
    </LayerCard>
  )
})

export default function Monitors({ channels, revision, messageFeed, refresh }: Props) {
  const [current, inspect] = useState<number>()
  const [editing, edit, visibility] = useDialogState<Monitor>()
  const [secret, reveal] = useState("")
  const { data, error, loading, feed } = useMonitors(revision)

  const open = useCallback((id?: number) => {
    inspect(id)
    window.scrollTo(0, 0)
  }, [])

  if (loading && !data) return <PageLoading section="#monitors" label="正在加载监控" />
  return (
    <>
      <Alert text={error} />
      {data && <MonitorList items={data} hidden={current !== undefined} inspect={open} />}
      {current !== undefined && (
        <MonitorDetails
          id={current}
          preview={data?.find((item) => item.id === current)}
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
          visibility={visibility}
          monitor={editing}
          channels={channels}
          close={() => edit(undefined)}
          saved={(key) => {
            if (key) reveal(key)
            else notify("监控已保存")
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
