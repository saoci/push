import type { ReactNode } from "react"
import { Button, RefreshButton, Select } from "@cloudflare/kumo"
import { ArrowDown, ArrowsClockwise, ArrowsDownUp, ArrowUp, CalendarBlank, PaperPlaneTilt, Plus } from "@phosphor-icons/react"
import { PageActions } from "./PageHeader"

// Loading and ready pages share their controls. Missing handlers keep actions disabled.
const pendingRefresh = <RefreshButton aria-label="刷新" disabled />

export function OverviewActions({ range = 7, setRange, refreshButton = pendingRefresh }: {
  range?: number
  setRange?: (days: number) => void
  refreshButton?: ReactNode
}) {
  return (
    <PageActions>
      <Select<number>
        aria-label="统计时段"
        value={range}
        disabled={!setRange}
        items={[7, 30].map((n) => ({ value: n, label: "近 " + n + " 天" }))}
        renderValue={(value) => (
          <span className="inline-item">
            <CalendarBlank className="range-calendar" size={16} />近 {value} 天
          </span>
        )}
        onValueChange={(v) => v && setRange?.(v)}
      />
      {refreshButton}
    </PageActions>
  )
}

export function MessageActions({ refreshButton = pendingRefresh, send }: { refreshButton?: ReactNode; send?: () => void }) {
  return (
    <PageActions>
      {refreshButton}
      <Button icon={PaperPlaneTilt} disabled={!send} onClick={send}>发送消息</Button>
    </PageActions>
  )
}

export function NewMonitorActions({ close, busy, disabled = true }: {
  close?: () => void
  busy?: boolean
  disabled?: boolean
}) {
  return (
    <PageActions>
      <Button disabled={!close || busy} onClick={close}>取消</Button>
      <Button type="submit" form="monitor" variant="primary" loading={busy} disabled={disabled}>创建监控</Button>
    </PageActions>
  )
}

export function DirectoryButtons({ add, sync, syncing, count, hasAccounts = true }: {
  add?: () => void
  sync?: () => void
  syncing?: string
  count?: number
  hasAccounts?: boolean
}) {
  return (
    <>
      <Button icon={Plus} onClick={add} disabled={!add}>添加账号</Button>
      {hasAccounts && (
        <Button
          icon={ArrowsClockwise} onClick={sync} loading={!!syncing} disabled={!sync || !count}
          title={count === undefined ? undefined : "同步 " + count + " 个账号的域名"}
        >
          {syncing || "同步域名"}
        </Button>
      )}
    </>
  )
}

export function ExpirySort({ sort = "none", toggle }: {
  sort?: "none" | "ascending" | "descending"
  toggle?: () => void
}) {
  const SortIcon = sort === "ascending" ? ArrowUp : sort === "descending" ? ArrowDown : ArrowsDownUp
  return (
    <Button
      variant="ghost" size="sm" type="button" className="dns-expiry-sort" data-direction={sort}
      aria-label={sort === "none" ? "按到期时间升序排列" : sort === "ascending" ? "按到期时间降序排列" : "恢复默认排序"}
      disabled={!toggle} onClick={toggle}
    >
      <span>到期<span className="dns-sort-suffix">时间</span></span>
      <SortIcon size={16} aria-hidden />
    </Button>
  )
}

const additions = { "#webhooks": "添加 Webhook", "#channels": "添加通道" }

export function AddPageAction({ section, add }: { section: keyof typeof additions; add?: () => void }) {
  return <PageActions><Button icon={Plus} disabled={!add} onClick={add}>{additions[section]}</Button></PageActions>
}

// Share the fixed instructions so they wrap to the same height while loading.
export const siteLogoHint = "支持 PNG、JPG、WebP 和 SVG，最大 5 MiB。建议使用正方形图片。"
export const siteNameHint = "显示在登录页、侧栏、浏览器标签页和消息分享页。"
export const httpTargetHint = "使用 GET 请求，默认收到 2xx 即成功，不跟随重定向。可在下方添加正文检查。"

export function PublicMonitorHint() {
  return <>仅控制默认页 <code>/status</code>。其他页面请在「状态页管理」中单独设置。</>
}

export const pushTokenDescription = "在浏览器中生成 PUSH_TOKEN，用于向任意已启用的通道发送消息。令牌只显示一次。"
export const guideIntro =
  "在「系统设置」中为脚本创建应用令牌并保存为 PUSH_TOKEN。也可使用已有的全局或通道令牌。绑定通道时省略 channel 和 to。"

const examples = {
  basic: "发送消息",
  group: "群组与 Markdown",
  once: "防止重复投递",
  async: "异步投递",
  status: "查询状态",
  retry: "重试明确失败项",
  legacy: "兼容接口",
  socket: "WebSocket",
  hook: "入站 Webhook",
}
export type Example = keyof typeof examples

export function GuideActions({ example = "basic", select }: { example?: Example; select?: (example: Example) => void }) {
  return (
    <PageActions>
      <Select<Example>
        aria-label="选择接入示例"
        value={example}
        items={examples}
        disabled={!select}
        onValueChange={(v) => v && select?.(v)}
      />
    </PageActions>
  )
}
