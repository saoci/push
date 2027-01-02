import { lazy, Suspense, useMemo, useState, type ReactNode } from "react"
import { ChartLegend, ChartPalette } from "@cloudflare/kumo"
import type { Counts } from "../api"
import { uptime, uptimePercent } from "../monitors"
import { Alert } from "./Common"
import { SectionPanel } from "./ListControls"
import { ChartLoading, Line } from "./Loading"
import { useTheme } from "../theme"

const TrendChart = lazy(() => import("./TrendChart"))
const pushMetrics = [
  { key: "total", name: "推送总量" },
  { key: "success", name: "成功" },
  { key: "failed", name: "失败" },
] as const
const monitorMetrics = [
  { key: "total", name: "检测次数" },
  { key: "availability", name: "可用率" },
  { key: "failed", name: "失败次数" },
] as const
type Metric = keyof Counts | "availability"

function color(key: Metric, dark: boolean) {
  return ChartPalette.text(key === "success" ? "secondary" : "primary", dark)
}

export function trendSeries(dates: Date[], stats: Counts[], selected?: Metric, { dark = false, monitor = false } = {}) {
  const metrics = monitor ? monitorMetrics : pushMetrics
  const series = metrics
    .filter(({ key }) => {
      if (selected && selected !== key) return false
      const count = monitor || key === "availability" ? "total" : key
      return stats.some((row) => row[count] > 0)
    })
    .map(({ key, name }) => ({
      name,
      color: color(key, dark),
      data: stats.map((row, i): [number, number] => {
        // A missing sample breaks the line. A failed check is a real zero.
        const value = key === "availability" ? uptimePercent([row.success, row.total]) : row[key]
        return [dates[i].getTime(), monitor && !row.total ? NaN : value]
      }),
    }))
  // Identical daily counts share one trace and one tooltip label.
  const distinct: typeof series = []
  for (const line of series) {
    const match = distinct.find((other) => other.data.every((point, i) => point[1] === line.data[i][1]))
    if (match) match.name += " / " + line.name
    else distinct.push(line)
  }
  return distinct
}

// Kumo's LargeItem loading state masks its name too. Keep the name and reserve just the value.
export function TrendMetricsLoading({ monitor = false, selected = monitor ? "availability" : "total" }: {
  monitor?: boolean
  selected?: Metric
}) {
  const dark = useTheme().theme === "dark"
  return (
    <div className="metrics" aria-busy="true">
      {(monitor ? monitorMetrics : pushMetrics).map(({ key, name }) => (
        <div className="metric pending-metric" key={key} data-inactive={key !== selected}>
          <div className="inline-item"><span className="dot" style={{ backgroundColor: color(key, dark) }} />{name}</div>
          <Line width={44} height={18} />
        </div>
      ))}
    </div>
  )
}

interface TrendProps {
  dates: Date[]
  stats?: Counts[]
  error: string
  monitor?: boolean
  children: ReactNode
}

export function Trend({ dates, stats, error, monitor = false, children }: TrendProps) {
  const dark = useTheme().theme === "dark"
  const [selected, select] = useState<Metric | undefined>(monitor ? "availability" : "total")
  const series = useMemo(
    () => stats ? trendSeries(dates, stats, selected, { dark, monitor }) : [],
    [stats, dates, selected, dark, monitor],
  )
  const metrics = monitor ? monitorMetrics : pushMetrics
  const totals = stats?.reduce((sum, row) => ({
    total: sum.total + row.total,
    success: sum.success + row.success,
    failed: sum.failed + row.failed,
  }), { total: 0, success: 0, failed: 0 })
  const empty = monitor ? "检测" : selected === "failed" ? "失败" : selected === "success" ? "成功" : "推送"

  return (
    <SectionPanel title={monitor ? "监控趋势" : "推送趋势"} bodyClassName="trend">
      {!stats && !error ? <TrendMetricsLoading monitor={monitor} selected={selected} /> : (
        <div className="metrics">
          {metrics.map(({ key, name }) => (
            <ChartLegend.LargeItem
              key={key}
              className="metric"
              name={name}
              color={color(key, dark)}
              value={!totals || error ? "—" : key === "availability"
                ? uptime([totals.success, totals.total]) : totals[key].toLocaleString()}
              inactive={!!selected && selected !== key}
              onClick={stats && !error ? () => select(!monitor && selected === key ? undefined : key) : undefined}
            />
          ))}
        </div>
      )}
      <div className="trend-plot">
        {error ? (
          <Alert text={error} />
        ) : stats && !series.length ? (
          <p role="status" className="muted">近 {dates.length - 1} 天暂无{empty}记录</p>
        ) : (
          <Suspense fallback={<ChartLoading />}>
            <TrendChart series={series} unit={selected === "availability" ? "%" : monitor ? "次" : "条"} />
          </Suspense>
        )}
      </div>
      {children}
    </SectionPanel>
  )
}
