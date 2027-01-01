import { Badge } from "@cloudflare/kumo"
import {
  BellRinging,
  Bird,
  ChatsCircle,
  DiscordLogo,
  Lightning,
  PaperPlaneTilt,
  TelegramLogo,
  Tray,
  WebhooksLogo,
} from "@phosphor-icons/react"
import type { Kind, Status } from "../api"

export const types = {
  inbox: "本地收件箱",
  webhook: "Webhook",
  telegram: "Telegram",
  feishu: "飞书",
  wecom: "企业微信",
  dingtalk: "钉钉",
  discord: "Discord",
  bark: "Bark",
}
const icons = {
  inbox: Tray,
  webhook: WebhooksLogo,
  telegram: TelegramLogo,
  feishu: Bird,
  wecom: ChatsCircle,
  dingtalk: Lightning,
  discord: DiscordLogo,
  bark: BellRinging,
}
const colors = {
  inbox: "#526279",
  webhook: "#b22651",
  telegram: "#159fdc",
  feishu: "#2877ee",
  wecom: "#2d9d57",
  dingtalk: "#138df2",
  discord: "#5865f2",
  bark: "#e36c0a",
}
export const statusLabels = { success: "成功", failed: "失败", pending: "发送中" }
const variants = { success: "success", failed: "error", pending: "secondary" } as const

export function Brand() {
  return (
    <div className="brand">
      <PaperPlaneTilt weight="fill" size={28} color="#f76b00" />
      Push
    </div>
  )
}

export function ChannelName({ kind, name }: { kind: Kind; name?: string }) {
  const Icon = icons[kind]
  return (
    <span className="inline-item channel-name" title={name || types[kind]}>
      <Icon
        aria-hidden
        color={colors[kind]}
        size={19}
        weight={kind === "webhook" ? "regular" : "fill"}
      />
      <span className="truncate-text">{name || types[kind]}</span>
    </span>
  )
}

export function StatusBadge({ status }: { status: Status }) {
  return (
    <Badge className="push-badge" variant={variants[status]}>
      <span className={"dot " + status} />
      {statusLabels[status]}
    </Badge>
  )
}

export function Alert({ text }: { text: string }) {
  return text ? (
    <p role="alert" className="problem">
      {text}
    </p>
  ) : null
}

export function timestamp(seconds: number) {
  const d = new Date(seconds * 1000)
  const pad = (n: number) => String(n).padStart(2, "0")
  return (
    [d.getFullYear(), pad(d.getMonth() + 1), pad(d.getDate())].join("-") +
    " " +
    [d.getHours(), d.getMinutes(), d.getSeconds()].map(pad).join(":")
  )
}
