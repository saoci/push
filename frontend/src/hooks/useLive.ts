import { useEffect, useState } from "react"

// Fetch carries the same session-bound header as the admin API. A lost stream
// falls back to polling until it reconnects. Coalesce bursts from group sends.
export function useLive(refresh: () => void, path = "/api/message/stream") {
  const [live, setLive] = useState(false)
  useEffect(() => {
    const abort = new AbortController()
    const { signal } = abort
    let online = false
    let retry = 0
    let pending = 0
    let delay = 1000
    const visible = () => {
      if (!document.hidden) refresh()
    }
    const schedule = () => {
      if (!pending)
        pending = window.setTimeout(() => {
          pending = 0
          visible()
        }, 250)
    }
    async function connect() {
      try {
        const response = await fetch(path, {
          headers: { "X-Gateway-Client": "web" },
          cache: "no-store",
          signal,
        })
        if (response.status === 401) {
          window.dispatchEvent(new Event("session-ended"))
          return
        }
        if (
          !response.ok ||
          !response.body ||
          !response.headers.get("content-type")?.includes("text/event-stream")
        )
          throw new Error()
        const reader = response.body.pipeThrough(new TextDecoderStream()).getReader()
        online = true
        delay = 1000
        setLive(true)
        let buffer = ""
        while (!signal.aborted) {
          const { value, done } = await reader.read()
          if (done) break
          buffer += value
          const lines = buffer.split("\n")
          buffer = lines.pop() ?? ""
          if (lines.some((line) => line.startsWith("data:"))) schedule()
        }
      } catch {
        /* Poll while the stream is unavailable. */
      }
      if (signal.aborted) return
      online = false
      setLive(false)
      retry = window.setTimeout(connect, delay)
      delay = Math.min(delay * 2, 30000)
    }
    const timer = window.setInterval(() => {
      if (!online) visible()
    }, 30000)
    document.addEventListener("visibilitychange", visible)
    void connect()
    return () => {
      abort.abort()
      clearInterval(timer)
      clearTimeout(retry)
      clearTimeout(pending)
      document.removeEventListener("visibilitychange", visible)
    }
  }, [refresh, path])
  return live
}
