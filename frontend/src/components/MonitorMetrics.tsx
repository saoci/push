import { statusLabel, uptime, type MonitorStatus } from "../monitors"
import { Line } from "./Loading"
import { useHistoryLength } from "./UptimeBar"

interface Summary {
  counts: Record<MonitorStatus, number>
  successes: number
  total: number
}

export function MonitorMetrics({ summary }: { summary?: Summary }) {
  return (
    <dl className="monitor-metrics">
      {(["up", "down", "paused"] as const).map((s) => (
        <div key={s}>
          <dt>{s === "up" ? "运行正常" : statusLabel[s]}</dt>
          <dd>{summary ? summary.counts[s] : <Line width={36} height={20} />}</dd>
        </div>
      ))}
      <div>
        <dt>24 小时可用率</dt>
        <dd>{summary ? uptime([summary.successes, summary.total]) : <Line width={56} height={20} />}</dd>
      </div>
    </dl>
  )
}

export function MonitorFootnote() {
  const length = useHistoryLength()
  return (
    <p className="monitor-footnote muted">
      色条显示近 {length} 天的检测结果（UTC），灰色表示无记录。可用率按成功次数占全部检测次数的比例计算。
    </p>
  )
}
