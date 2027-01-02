import { useEffect, useRef, useState } from "react"
import { TimeseriesChart, type TimeseriesData } from "@cloudflare/kumo/components/chart"
import * as echarts from "echarts/core"
import { LineChart } from "echarts/charts"
import {
  AriaComponent,
  BrushComponent,
  GridComponent,
  ToolboxComponent,
  TooltipComponent,
} from "echarts/components"
import { CanvasRenderer } from "echarts/renderers"
import { useTheme } from "../theme"

echarts.use([
  LineChart,
  GridComponent,
  TooltipComponent,
  BrushComponent,
  ToolboxComponent,
  AriaComponent,
  CanvasRenderer,
])

const date = new Intl.DateTimeFormat("zh-CN", { month: "2-digit", day: "2-digit" })
const fullDate = new Intl.DateTimeFormat("zh-CN", { dateStyle: "long" })
const percent = (value: number) => value.toLocaleString("zh-CN", { maximumFractionDigits: 2 }) + "%"
const update = { replaceMerge: ["series"] }

// Keep ticks evenly spaced and readable even when availability is close to 100%.
function percentageAxis(values: number[]) {
  const low = Math.min(...values)
  const high = Math.max(...values)
  const interval = [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 20, 25]
    .find((step) => 4 * step >= high - low) ?? 25
  const max = Math.min(100, Math.max(4, Math.ceil(high / interval)) * interval)
  const min = Math.max(0, Math.min(max - 4 * interval, Math.floor(low / interval) * interval))
  return { min, max, interval }
}

export default function TrendChart({ series, unit }: { series: TimeseriesData[]; unit: "条" | "次" | "%" }) {
  const { theme } = useTheme()
  const chart = useRef<echarts.ECharts | null>(null)
  const [index, setIndex] = useState<number>()
  const points = series[0]?.data ?? []
  const point = index === undefined ? undefined : points[index]
  const label = series.map((s) => s.name).join("、")
  const format = (value: number) => {
    if (!Number.isFinite(value)) return "无检测记录"
    return unit === "%" ? value.toFixed(2) + "%" : value.toLocaleString() + " " + unit
  }

  useEffect(() => {
    if (!chart.current || !series.length) return
    // Kumo hides point symbols by default. Show them on sparse histories so
    // isolated samples remain visible without connecting gaps.
    const values = series[0].data.map(([, value]) => value).filter(Number.isFinite)
    const sparse = values.length < series[0].data.length
    chart.current.setOption({
      ...(unit === "%" && { yAxis: percentageAxis(values) }),
      series: series.map((_, i) => ({
        showSymbol: sparse,
        symbolSize: 6,
        lineStyle: { type: ["solid", "dashed", "dotted"][i] },
      })),
    }, { lazyUpdate: true })
  }, [series, theme, unit])

  return (
    <figure
      className="history-chart"
      aria-label={label ? "每日" + label : "正在加载趋势"}
      onFocus={(e) => e.target.matches(":focus-visible") && setIndex(points.length - 1)}
      onBlur={() => setIndex(undefined)}
      onPointerMove={() => setIndex(undefined)}
      onKeyDown={(e) => {
        if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return
        e.preventDefault()
        const next = (index ?? points.length - 1) + (e.key === "ArrowLeft" ? -1 : 1)
        setIndex(Math.max(0, Math.min(next, points.length - 1)))
      }}
    >
      <TimeseriesChart
        key={theme + unit}
        ref={chart}
        isDarkMode={theme === "dark"}
        echarts={echarts}
        data={series}
        loading={!points.length}
        height={200}
        xAxisTickCount={6}
        xAxisTickFormat={date.format}
        yAxisTickCount={4}
        yAxisMinInterval={unit === "%" ? 0.01 : 1}
        yAxisTickFormat={unit === "%" ? percent : undefined}
        tooltipTimestampFormat={fullDate.format}
        tooltipValueFormat={format}
        optionUpdateBehavior={update}
        ariaDescription={label + "，按左右方向键逐日查看。"}
      />
      <figcaption aria-live="polite">
        {point && index !== undefined && (
          <>
            {date.format(point[0])}
            {series.map((s) => " · " + s.name + " " + format(s.data[index][1]))}
          </>
        )}
      </figcaption>
    </figure>
  )
}
