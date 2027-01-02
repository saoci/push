import { useState } from "react"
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
const count = (value: number) => value.toLocaleString() + " 条"
const update = { replaceMerge: ["series"] }

export default function TrendChart({ series }: { series: TimeseriesData[] }) {
  const { theme } = useTheme()
  const [index, setIndex] = useState<number>()
  const points = series[0]?.data ?? []
  const point = index === undefined ? undefined : points[index]

  return (
    <figure
      className="history-chart"
      aria-label="每日推送量"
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
        key={theme}
        isDarkMode={theme === "dark"}
        echarts={echarts}
        data={series}
        loading={!points.length}
        height={232}
        xAxisTickCount={6}
        xAxisTickFormat={date.format}
        yAxisTickCount={4}
        yAxisMinInterval={1}
        tooltipTimestampFormat={fullDate.format}
        tooltipValueFormat={count}
        optionUpdateBehavior={update}
        ariaDescription={series.map((s) => s.name).join("、") + "，按左右方向键逐日查看。"}
      />
      <figcaption aria-live="polite">
        {point && index !== undefined && (
          <>
            {date.format(point[0])}
            {series.map((s) => " · " + s.name + " " + count(s.data[index][1]))}
          </>
        )}
      </figcaption>
    </figure>
  )
}
