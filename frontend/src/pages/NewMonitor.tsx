import { useState } from "react"
import type { Channel } from "../api"
import { notify } from "../components/Common"
import { MonitorForm } from "../components/MonitorForm"
import { OneTimeKey } from "../components/Secrets"
import "../monitors.css"

export default function NewMonitor({ channels, refresh }: { channels: Channel[]; refresh: () => void }) {
  const [secret, reveal] = useState("")

  function back() {
    location.replace("#monitors")
  }

  return (
    <>
      <MonitorForm
        channels={channels}
        close={back}
        saved={(key) => {
          refresh()
          if (key) return reveal(key)
          notify("监控已创建")
          back()
        }}
      />
      <OneTimeKey
        label="心跳地址"
        value={secret ? location.origin + "/heartbeat/" + secret : ""}
        close={back}
      />
    </>
  )
}
