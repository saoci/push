import { useState, type ReactNode } from "react"
import { Badge, Banner, Collapsible, createKumoToastManager, Tooltip } from "@cloudflare/kumo"
import {
  CheckCircleIcon, CircleHalfIcon, ClockCountdownIcon, Envelope, HourglassIcon,
  PlugsConnected, QuestionIcon, Stack, Tray, WebhooksLogo, XCircleIcon,
} from "@phosphor-icons/react"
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
const statusIcons = {
  success: CheckCircleIcon,
  failed: XCircleIcon,
  unknown: QuestionIcon,
  partial: CircleHalfIcon,
  pending: HourglassIcon,
  queued: ClockCountdownIcon,
}

export function ChannelName({ kind, name, showLogo = true }: { kind: Kind; name?: string; showLogo?: boolean }) {
  return (
    <Tooltip content={name || types[kind]} render={<span className="inline-item channel-name" />}>
      {showLogo && <ChannelLogo kind={kind} />}
      <span className="truncate-text">{name || types[kind]}</span>
    </Tooltip>
  )
}

export function StatusBadge({ message, iconOnly }: { message: Message; iconOnly?: boolean }) {
  const status = message.failure_kind ?? message.status
  const style = status === "rejected" ? "failed" : status
  const label = statusLabels[status]
  if (iconOnly) {
    return (
      <Tooltip content={label} render={<span role="img" tabIndex={0} aria-label={label} className="inline-flex rounded-full" />}>
        <Badge icon={statusIcons[style]} variant={variants[style]} className="size-5 justify-center p-0">{null}</Badge>
      </Tooltip>
    )
  }
  return (
    <Badge className="gateway-badge" variant={variants[style]}>
      <span className={"dot " + style} />
      {label}
    </Badge>
  )
}

export function Alert({ text }: { text: string }) {
  return text ? <Banner role="alert" variant="error" description={text} className="problem" /> : null
}

export const toasts = createKumoToastManager()

export function notify(title: string, description?: string) {
  toasts.add({ title, description })
}

interface DisclosureProps {
  title: string
  disabled?: boolean
  children?: ReactNode
  className?: string
  open?: boolean
  onOpenChange?: (open: boolean) => void
  keepMounted?: boolean
}

export function Disclosure({ title, children, className, disabled, open, onOpenChange, keepMounted }: DisclosureProps) {
  const [expanded, setExpanded] = useState(false)
  const visible = open ?? expanded
  const toggle = onOpenChange ?? setExpanded
  return (
    <Collapsible.Root open={visible} onOpenChange={toggle} className={className} disabled={disabled}>
      <Collapsible.DefaultTrigger>{title}</Collapsible.DefaultTrigger>
      <Collapsible.Panel
        className="extra"
        keepMounted={keepMounted}
        onInvalidCapture={(event) => {
          if (visible || !(event.target instanceof HTMLElement)) return
          const field = event.target
          toggle(true)
          requestAnimationFrame(() => field.focus())
        }}
      >
        {children}
      </Collapsible.Panel>
    </Collapsible.Root>
  )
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
