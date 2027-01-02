import { useMemo } from "react"
import { Empty, Link } from "@cloudflare/kumo"
import { Plus, Pulse } from "@phosphor-icons/react"
import { useRemote } from "../api"
import { useMonitorFeed } from "../hooks/useMonitors"
import { type Counts, type MonitorStatus, statusLabel } from "../monitors"
import { SectionPanel, ViewAll } from "./ListControls"
import { Trend } from "./Trend"

type Summary = Record<MonitorStatus, number> & { days: Counts[] }
const statuses = ["up", "down", "maintenance", "paused", "unknown"] as const

export default function MonitorSummary({ revision, dates, edges }: {
  revision: number
  dates: Date[]
  edges: string
}) {
  const feed = useMonitorFeed()
  const { data, error } = useRemote<Summary>("monitors/summary?edges=" + edges, revision, feed)
  const stats = useMemo(() => data?.days.map(([success, total]) => ({
    success, total, failed: total - success,
  })), [data])
  if (data && !error && !statuses.some((status) => data[status])) {
    return (
      <SectionPanel title="监控趋势" bodyClassName="trend-empty">
        <Empty
          className="panel-empty"
          size="sm"
          icon={<Pulse size={28} />}
          title="暂无监控"
          contents={<Link href="#monitors/new" variant="current"><Plus size={16} aria-hidden />添加监控</Link>}
        />
      </SectionPanel>
    )
  }
  return (
    <Trend monitor dates={dates} stats={stats} error={error}>
      <div className="stats-more monitor-summary">
        <div className="inline-item wrap-items">
          {data && !error && statuses.map((status) => data[status] > 0 && (
            <span key={status}>{statusLabel[status]} <strong>{data[status]}</strong></span>
          ))}
        </div>
        <ViewAll href="#monitors" label="查看全部监控" />
      </div>
    </Trend>
  )
}
