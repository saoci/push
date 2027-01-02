import { Field, LayerCard, Link, SkeletonLine } from "@cloudflare/kumo"
import { Brand } from "./Brand"
import { ThemePicker } from "./ThemePicker"
import { useHistoryLength } from "./UptimeBar"

export function Line({ width = "100%", height = 21 }: { width?: number | string; height?: number | string }) {
  return (
    <div style={{ width, maxWidth: "100%", minWidth: 0 }}>
      <SkeletonLine minWidth={100} maxWidth={100} blockHeight={height} className="rounded-full" />
    </div>
  )
}

export function ControlLoading({ width, className = "" }: { width?: number; className?: string }) {
  return (
    <div aria-hidden className={"pending-control " + className} style={{ width }}>
      <SkeletonLine minWidth={100} maxWidth={100} className="h-9 rounded-lg" />
    </div>
  )
}

export function UptimeLoading() {
  const days = useHistoryLength()
  return (
    <div className="uptime-bar pending-uptime" aria-hidden style={{ maskSize: 100 / days + "% 100%" }}>
      <SkeletonLine className="h-full" minWidth={100} maxWidth={100} />
    </div>
  )
}

export function FieldLoading({ label, description }: { label: string; description?: string }) {
  return (
    <Field label={label} description={description}>
      <ControlLoading />
    </Field>
  )
}

export function SessionLoading() {
  return (
    <main className="login">
      <div className="login-tools"><ThemePicker disabled /></div>
      <LayerCard className="login-panel" role="status" aria-label="正在检查登录状态" aria-busy="true">
        <Brand />
        <div aria-hidden>
          <h1>登录控制台</h1>
          <Line width="76%" />
        </div>
        <div className="fields" aria-hidden>
          <FieldLoading label="管理令牌" />
          <ControlLoading />
        </div>
        <Link href="/status" variant="current">查看服务状态</Link>
      </LayerCard>
    </main>
  )
}

export function RowLoading({ label, rows = 3 }: { label: string; rows?: number }) {
  return (
    <div className="pending-rows" role="status" aria-label={label} aria-busy="true">
      {Array.from({ length: rows }, (_, i) => (
        <div key={i} aria-hidden className="pending-row">
          <Line width={["68%", "46%", "82%"][i % 3]} />
          <Line width="60%" />
          <Line width="48%" />
          <Line width="80%" />
        </div>
      ))}
    </div>
  )
}

export function ChartLoading({ height = 200 }: { height?: number }) {
  return (
    <div className="pending-chart" style={{ height }} role="status" aria-label="正在加载趋势" aria-busy="true">
      {Array.from({ length: 5 }, (_, i) => (
        <div className="pending-axis" key={i} aria-hidden><Line width={22} height={12} /></div>
      ))}
      <div className="pending-ticks" aria-hidden>
        {Array.from({ length: 6 }, (_, i) => <Line key={i} width={30} height={12} />)}
      </div>
    </div>
  )
}
