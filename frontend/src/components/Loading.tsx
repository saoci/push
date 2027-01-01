import { LayerCard, Loader, SkeletonLine } from "@cloudflare/kumo"
import { Brand } from "./Common"

function Line({ width = 100, height = 22 }: { width?: number; height?: number }) {
  return <SkeletonLine minWidth={width} maxWidth={width} blockHeight={height} />
}

export function SessionLoading() {
  return (
    <main className="login">
      <LayerCard className="login-panel" aria-busy="true">
        <div className="inline-item">
          <Brand />
          <Loader size="sm" aria-label="正在检查登录状态" />
        </div>
        <div aria-hidden>
          <Line width={38} height={32} />
          <Line width={74} />
        </div>
        <div aria-hidden>
          <Line width={25} />
          <Line height={48} />
          <Line height={48} />
        </div>
      </LayerCard>
    </main>
  )
}

export function RowLoading({ label, rows = 5 }: { label: string; rows?: number }) {
  return (
    <div className="pending-rows" aria-busy="true">
      <div className="inline-item muted">
        <Loader aria-label={label} size="sm" />
        {label}
      </div>
      {Array.from({ length: rows }, (_, i) => (
        <div key={i} aria-hidden className="pending-row">
          <Line width={[72, 53, 86, 62, 74][i % 5]} />
          <Line width={60} />
          <Line width={48} />
          <Line width={80} />
        </div>
      ))}
    </div>
  )
}

export function PanelLoading({ label }: { label: string }) {
  return (
    <LayerCard>
      <RowLoading label={label} rows={3} />
    </LayerCard>
  )
}

export function ChartLoading() {
  return (
    <div className="pending-chart" aria-busy="true">
      <div className="inline-item muted">
        <Loader aria-label="正在加载趋势" size="sm" />
        正在加载趋势
      </div>
      <div aria-hidden>
        {[86, 60, 94, 76].map((n) => (
          <Line key={n} width={n} />
        ))}
      </div>
    </div>
  )
}
