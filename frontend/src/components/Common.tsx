import { Badge } from "@cloudflare/kumo"
import { Envelope, PlugsConnected, Stack, Tray, WebhooksLogo } from "@phosphor-icons/react"
import bark from "../logos/bark.png"
import dingtalk from "../logos/dingtalk.svg"
import discord from "../logos/discord.svg"
import feishu from "../logos/feishu.svg"
import qq from "../logos/qq.svg"
import telegram from "../logos/telegram.svg"
import tencent from "../logos/tencentcloud.svg"
import wechat from "../logos/wechat.svg"
import wecom from "../logos/wecom.svg"
import type { Kind, Message } from "../api"

export const types = {
  inbox: "本地收件箱",
  webhook: "Webhook",
  telegram: "Telegram",
  feishu: "飞书",
  wecom: "企业微信",
  dingtalk: "钉钉",
  discord: "Discord",
  bark: "Bark",
  group: "通道群组",
  smtp: "SMTP 邮件",
  wechat_test: "微信测试号",
  wecom_app: "企业微信应用",
  feishu_app: "飞书自建应用",
  onebot: "QQ · OneBot",
  tencent_alarm: "腾讯云告警",
  websocket: "WebSocket",
}

const logos = {
  inbox: { Icon: Tray, color: "#6553e9" },
  webhook: { Icon: WebhooksLogo, color: "#b22651" },
  telegram,
  wecom,
  feishu,
  dingtalk,
  discord,
  bark,
  smtp: { Icon: Envelope, color: "#1671c9" },
  websocket: { Icon: PlugsConnected, color: "#117d72" },
  wechat_test: wechat,
  wecom_app: wecom,
  feishu_app: feishu,
  onebot: qq,
  tencent_alarm: tencent,
  group: { Icon: Stack, color: "#526073" },
}

export function ChannelLogo({ kind, size = 19 }: { kind: Kind; size?: number }) {
  const logo = logos[kind]
  if (typeof logo === "string")
    return <img className="channel-logo" src={logo} width={size} height={size} alt="" />
  return (
    <span
      className="channel-logo"
      style={{ width: size, height: size, background: logo.color }}
      aria-hidden
    >
      <logo.Icon size={Math.round(size * 0.75)} weight="bold" />
    </span>
  )
}

export const statusLabels = {
  success: "成功",
  failed: "失败",
  pending: "发送中",
  queued: "排队中",
  rejected: "明确失败",
  unknown: "结果未知",
  partial: "部分送达",
}
const variants = {
  success: "success",
  failed: "error",
  unknown: "secondary",
  partial: "secondary",
  pending: "secondary",
  queued: "info",
} as const

export function Brand() {
  return (
    <div className="brand">
      <img src="/push.svg" width={29} height={29} alt="" />
      <span>Push</span>
    </div>
  )
}

export function ChannelName({ kind, name }: { kind: Kind; name?: string }) {
  return (
    <span className="inline-item channel-name" title={name || types[kind]}>
      <ChannelLogo kind={kind} />
      <span className="truncate-text">{name || types[kind]}</span>
    </span>
  )
}

export function StatusBadge({ message }: { message: Message }) {
  const status = message.failure_kind ?? message.status
  const style = status === "rejected" ? "failed" : status
  return (
    <Badge className="push-badge" variant={variants[style]}>
      <span className={"dot " + style} />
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
