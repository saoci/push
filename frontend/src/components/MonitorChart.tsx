import { ChartPalette, TimeseriesChart, type TimeseriesData } from "@cloudflare/kumo/components/chart"
import * as echarts from "echarts/core"
import { LineChart } from "echarts/charts"
import { AriaComponent, BrushComponent, GridComponent, ToolboxComponent, TooltipComponent } from "echarts/components"
import { CanvasRenderer } from "echarts/renderers"
import type { MonitorDetail } from "../monitors"
import { timestamp } from "./Common"
import { useTheme } from "../theme"

echarts.use([LineChart, GridComponent, TooltipComponent, BrushComponent, ToolboxComponent, AriaComponent, CanvasRenderer])

const clock = new Intl.DateTimeFormat("zh-CN", { timeStyle: "medium", hour12: false })
const date = new Intl.DateTimeFormat("zh-CN", { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" })
const ms = (value: number) => value.toLocaleString() + " ms"

export default function MonitorChart({ checks }: { checks: MonitorDetail["checks"] }) {
  const { theme } = useTheme()
  const dark = theme === "dark"
  const points: TimeseriesData["data"] = []
  for (const check of checks) {
    if (check.ms !== null) points.push([check.at * 1000, check.ms])
  }
  const longer = checks.at(-1)!.at - checks[0].at >= 86400
  return (
    <TimeseriesChart
      key={theme}
      echarts={echarts}
      data={[{ name: "检测耗时", color: ChartPalette.categorical(0, dark), data: points }]}
      isDarkMode={dark}
      height={212}
      xAxisTickCount={5}
      xAxisTickFormat={longer ? date.format : clock.format}
      yAxisTickCount={4}
      yAxisMinInterval={1}
      yAxisTickFormat={ms}
      tooltipTimestampFormat={(at) => timestamp(at / 1000)}
      tooltipValueFormat={ms}
      ariaDescription={"最近 " + points.length + " 次检测的耗时，包括失败的检测。详细数据可在最近检测记录中查看。"}
    />
  )
}
