import { useCallback, useState } from "react"
import { LayerCard, Link } from "@cloudflare/kumo"
import { CaretRight, Pulse } from "@phosphor-icons/react"
import { useRemote } from "../api"
import { useLive } from "../hooks/useLive"
import { type MonitorStatus, statusLabel } from "../monitors"
import { Alert } from "./Common"

export default function MonitorSummary({ revision }: { revision: number }) {
  const [feed, update] = useState(0)
  useLive(useCallback(() => update((n) => n + 1), []), "/api/monitors/stream")
  const { data, error } = useRemote<Record<MonitorStatus, number>>("monitors/summary", revision, feed)
  if (error) return <Alert text={error} />
  if (!data || !Object.values(data).some(Boolean)) return null

  return (
    <LayerCard className="flush">
      <Link variant="plain" className="panel-head wrap-items" href="#monitors">
        <h2 className="inline-item"><Pulse size={18} />服务监控</h2>
        <div className="inline-item wrap-items">
          {(["down", "up", "maintenance", "paused", "unknown"] as const).map((status) => {
            const count = data[status]
            return count > 0 && (
              <span className="inline-item" key={status}>
                <span className={"dot " + (status === "up" ? "success" : status === "down" ? "failed" : "")} />
                {statusLabel[status]} {count}
              </span>
            )
          })}
          <CaretRight size={16} aria-hidden />
        </div>
      </Link>
    </LayerCard>
  )
}
