import { lazy, Suspense, useMemo, useState } from "react"
import { ChartLegend, ChartPalette, LayerCard, Select } from "@cloudflare/kumo"
import { CalendarBlank } from "@phosphor-icons/react"
import { useRemote, type Counts } from "../api"
import { Disclosure, Alert } from "./Common"
import { ChannelStats } from "./ChannelStats"
import { ChartLoading } from "./Loading"
import { useTheme } from "../theme"

const TrendChart = lazy(() => import("./TrendChart"))
const shortDate = new Intl.DateTimeFormat("zh-CN", { month: "2-digit", day: "2-digit" })

function metrics(dark: boolean) {
  return [
    { key: "total", name: "推送总量", color: ChartPalette.categorical(0, dark) },
    { key: "success", name: "成功", color: ChartPalette.semantic("Success", dark) },
    { key: "failed", name: "失败", color: ChartPalette.semantic("Attention", dark) },
  ] as const
}

function days(count: number, today: Date) {
  return Array.from(
    { length: count + 1 },
    (_, i) => new Date(today.getFullYear(), today.getMonth(), today.getDate() + i - count + 1),
  )
}

export function trendSeries(dates: Date[], stats: Counts[], selected?: keyof Counts, dark = false) {
  return metrics(dark)
    .filter(({ key }) => !selected || selected === key)
    .map(({ key, name, color }) => ({
      name,
      color,
      data: stats.map((row, i): [number, number] => [dates[i].getTime(), row[key]]),
    }))
}

export function Trend({ revision }: { revision: number }) {
  const { theme } = useTheme()
  const dark = theme === "dark"
  const colors = useMemo(() => metrics(dark), [dark])
  const [range, setRange] = useState(7)
  const [selected, select] = useState<keyof Counts>()
  const today = new Date().setHours(0, 0, 0, 0)
  const dates = useMemo(() => days(range, new Date(today)), [range, today])
  const { data, error } = useRemote<Counts[]>(
    "stats?edges=" + dates.map((d) => d.getTime() / 1000).join(","),
    revision,
  )
  const stats = data?.length === range ? data : undefined
  const series = useMemo(
    () => (stats ? trendSeries(dates, stats, selected, dark) : []),
    [stats, dates, selected, dark],
  )

  return (
    <LayerCard className="trend">
      <div className="metrics">
        {colors.map(({ key, name, color }) => (
          <ChartLegend.LargeItem
            key={key}
            className="metric"
            name={name}
            color={color}
            value={
              error || !stats ? "–" : stats.reduce((sum, row) => sum + row[key], 0).toLocaleString()
            }
            loading={!stats && !error}
            inactive={!!selected && selected !== key}
            onClick={stats && !error ? () => select(selected === key ? undefined : key) : undefined}
          />
        ))}
        <div className="range">
          <span className="range-dates muted">
            {shortDate.format(dates[0])} – {shortDate.format(dates[range - 1])}
          </span>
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
      {error ? (
        <Alert text={error} />
      ) : (
        <Suspense fallback={<ChartLoading />}>
          <TrendChart series={series} />
        </Suspense>
      )}
      <Disclosure title="通道统计与失败原因" className="stats-more">
        <ChannelStats dates={dates} revision={revision} />
      </Disclosure>
    </LayerCard>
  )
}
