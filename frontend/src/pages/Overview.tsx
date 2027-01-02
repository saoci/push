import { useEffect, useMemo, useState, type ReactNode } from "react"
import { Grid } from "@cloudflare/kumo"
import { useRemote, type Counts } from "../api"
import { ChannelStats } from "../components/ChannelStats"
import { Disclosure } from "../components/Common"
import MonitorSummary from "../components/MonitorSummary"
import { OverviewActions } from "../components/PageControls"
import { Trend } from "../components/Trend"

function midnight() {
  return new Date().setHours(0, 0, 0, 0)
}

function useDates(range: number) {
  const [today, setToday] = useState(midnight)
  useEffect(() => {
    const update = () => setToday(midnight())
    const timer = window.setTimeout(update, new Date(today).setHours(24) - Date.now())
    document.addEventListener("visibilitychange", update)
    return () => {
      window.clearTimeout(timer)
      document.removeEventListener("visibilitychange", update)
    }
  }, [today])
  return useMemo(() => {
    const date = new Date(today)
    return Array.from({ length: range + 1 }, (_, i) =>
      new Date(date.getFullYear(), date.getMonth(), date.getDate() + i - range + 1),
    )
  }, [range, today])
}

export default function Overview({ revision, feed, refreshButton }: {
  revision: number
  feed: number
  refreshButton: ReactNode
}) {
  const [range, setRange] = useState(7)
  const dates = useDates(range)
  const edges = dates.map((d) => d.getTime() / 1000).join(",")
  const { data, error } = useRemote<Counts[]>("stats?edges=" + edges, revision, feed)
  return (
    <>
      <OverviewActions range={range} setRange={setRange} refreshButton={refreshButton} />
      <Grid variant="2up" className="overview-trends">
        <Trend dates={dates} stats={data} error={error}>
          <Disclosure title="通道统计与失败原因" className="stats-more">
            <ChannelStats dates={dates} revision={revision + feed} />
          </Disclosure>
        </Trend>
        <MonitorSummary revision={revision} dates={dates} edges={edges} />
      </Grid>
    </>
  )
}
