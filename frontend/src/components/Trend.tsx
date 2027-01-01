import { useState } from "react"
import { ChartLoading } from "./Loading"
import { LayerCard, Select, SkeletonLine } from "@cloudflare/kumo"
import { CalendarBlank } from "@phosphor-icons/react"
import { useRemote, type Counts } from "../api"
import { Alert } from "./Common"
import { ChannelStats } from "./ChannelStats"

function days(count: number) {
  const today = new Date()
  return Array.from(
    { length: count + 1 },
    (_, i) => new Date(today.getFullYear(), today.getMonth(), today.getDate() + i - count + 1),
  )
}
const label = (d: Date) =>
  [d.getMonth() + 1, d.getDate()].map((n) => String(n).padStart(2, "0")).join("/")
function Graph({ data, dates }: { data: Counts[]; dates: Date[] }) {
  const [current, hover] = useState<number>()
  const max = Math.max(3, ...data.map((d) => d.total))
  const unit = 10 ** Math.floor(Math.log10(max / 3))
  const step = Math.ceil(max / (3 * unit)) * unit
  const points = data.map((d, i) => ({
    x: (100 * i) / (data.length - 1),
    y: 100 - (100 * d.total) / (3 * step),
  }))
  const path = points.map(({ x, y }) => [x, y].join(",")).join(" ")
  const last = data.length - 1
  return (
    <figure className="history-chart" aria-label="每日推送量">
      <div className="plot">
        {[0, 1, 2, 3].map((k) => (
          <div className="guide" key={k} style={{ top: (k * 100) / 3 + "%" }}>
            <span>{(3 - k) * step}</span>
          </div>
        ))}
        <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden>
          <defs>
            <linearGradient id="under-line" x2="0" y2="1">
              <stop stopColor="currentColor" stopOpacity=".13" />
              <stop offset="1" stopColor="currentColor" stopOpacity=".015" />
            </linearGradient>
          </defs>
          <polygon points={"0,100 " + path + " 100,100"} fill="url(#under-line)" />
          <polyline
            points={path}
            stroke="currentColor"
            strokeWidth="2.3"
            vectorEffect="non-scaling-stroke"
            fill="none"
          />
        </svg>
        {points.map(({ x, y }, i) => {
          const text = label(dates[i]) + " · " + data[i].total + " 条"
          return (
            <button
              key={i}
              aria-label={text}
              className="point"
              style={{ top: y + "%", left: x + "%" }}
              onMouseEnter={() => hover(i)}
              onFocus={() => hover(i)}
              onBlur={() => hover(undefined)}
              onMouseLeave={() => hover(undefined)}
              onClick={() => hover(i)}
            >
              {i === current && (
                <span style={{ left: x < 20 ? "0" : undefined, right: x > 80 ? "0" : undefined }}>
                  {text}
                </span>
              )}
            </button>
          )
        })}
      </div>
      <div className="axis">
        {data.map(
          (_, i) =>
            (last === 6 || (i % 5 === 0 && i < last - 2) || i === last) && (
              <span
                className={
                  (i % 2 === 1 && last === 6) || (last > 6 && i % 10 !== 0 && i !== last)
                    ? "wide-date"
                    : ""
                }
                key={i}
                style={{ left: (100 * i) / last + "%" }}
              >
                {label(dates[i])}
              </span>
            ),
        )}
      </div>
    </figure>
  )
}

export function Trend({ revision }: { revision: number }) {
  const [expanded, expand] = useState(false)
  const [range, setRange] = useState(7)
  const dates = days(range)
  const { data, error } = useRemote<Counts[]>(
    "stats?edges=" + dates.map((d) => d.getTime() / 1000).join(","),
    revision,
  )
  const stats = data?.length === range ? data : undefined
  const sum = (key: keyof Counts) =>
    error ? (
      "–"
    ) : stats ? (
      stats.reduce((total, row) => total + row[key], 0).toLocaleString()
    ) : (
      <SkeletonLine minWidth={40} maxWidth={40} blockHeight={21} />
    )
  return (
    <LayerCard className="trend">
      <div className="metrics">
        <div>
          推送总量<div className="metric-value">{sum("total")}</div>
        </div>
        <div>
          <span className="inline-item">
            <span className="dot success" />
            成功
          </span>
          <div className="metric-value">{sum("success")}</div>
        </div>
        <div>
          <span className="inline-item">
            <span className="dot failed" />
            失败
          </span>
          <div className="metric-value">{sum("failed")}</div>
        </div>
        <div className="range">
          <Select<number>
            aria-label="统计时段"
            value={range}
            items={[7, 30].map((n) => ({ value: n, label: "近 " + n + " 天" }))}
            renderValue={(value) => (
              <span className="inline-item">
                <CalendarBlank size={16} />近 {value} 天
              </span>
            )}
            onValueChange={(v) => v && setRange(v)}
          />
        </div>
      </div>
      {error ? <Alert text={error} /> : stats ? <Graph data={stats} dates={dates} /> : <ChartLoading />}
      <details className="extra stats-more" onToggle={(e) => expand(e.currentTarget.open)}>
        <summary>通道统计与失败原因</summary>
        {expanded && <ChannelStats dates={dates} revision={revision} />}
      </details>
    </LayerCard>
  )
}
