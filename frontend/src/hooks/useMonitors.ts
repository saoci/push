import { useCallback, useState } from "react"
import { useRemote } from "../api"
import type { Monitor } from "../monitors"
import { useLive } from "./useLive"

export function useMonitorFeed() {
  const [feed, update] = useState(0)
  useLive(useCallback(() => update((n) => n + 1), []), "/api/monitors/stream")
  return feed
}

export function useMonitors(revision: number) {
  const feed = useMonitorFeed()
  const monitors = useRemote<Monitor[]>("monitors", revision, feed)
  return { ...monitors, feed }
}
