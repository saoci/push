import { Button, Grid, Input, LayerCard, Link, RefreshButton, Select, SkeletonLine, Switch } from "@cloudflare/kumo"
import { ArrowSquareOut, ArrowsClockwise, CaretDown, ListChecks, Plus, Trash, UploadSimple } from "@phosphor-icons/react"
import { kindLabel, statusLabel } from "../monitors"
import { GuideFields } from "./GuideFields"
import { Disclosure } from "./Common"
import { ListPanel, ListSearch, SectionPanel, ViewAll } from "./ListControls"
import { ChartLoading, ControlLoading, FieldLoading, Line, UptimeLoading } from "./Loading"
import {
  AddPageAction, DirectoryButtons, ExpirySort, GuideActions, MessageActions, NewMonitorActions,
  OverviewActions, PublicMonitorHint, guideIntro, httpTargetHint, pushTokenDescription, siteLogoHint, siteNameHint,
} from "./PageControls"
import { MonitorMetrics, MonitorFootnote } from "./MonitorMetrics"
import { PageActions } from "./PageHeader"
import { BackupPanel, GithubPanel, StorageLoading } from "./SettingsPanels"
import { TableLoading } from "./TableLoading"
import { TrendMetricsLoading } from "./Trend"
import "../dns.css"
import "../monitors.css"

function OverviewLoading() {
  return (
    <Grid variant="2up" className="overview-trends">
      {["推送趋势", "监控趋势"].map((title, index) => (
        <SectionPanel key={title} title={title} bodyClassName="trend">
          <TrendMetricsLoading monitor={index === 1} />
          <div className="trend-plot"><ChartLoading /></div>
          {index === 0 ? <Disclosure disabled title="通道统计与失败原因" className="stats-more" /> : (
            <div className="stats-more monitor-summary">
              <Line width={52} />
              <ViewAll href="#monitors" label="查看全部监控" />
            </div>
          )}
        </SectionPanel>
      ))}
    </Grid>
  )
}

export function MessagesLoading({ recent = false }: { recent?: boolean }) {
  const toolbar = recent ? (
    <><h2>最近消息</h2><ViewAll href="#messages" label="查看全部消息" /></>
  ) : (
    <div className="filters history-filters">
      <ListSearch label="搜索消息" placeholder="搜索标题、正文、通道或编号" value=""
        filters={{ label: "搜索和筛选消息", count: 0, open: false }} />
      <Select aria-label="筛选状态" value="all" items={{ all: "全部状态" }} disabled />
      <Switch label="按批次" checked={false} disabled />
      <div className="muted"><Line width={72} /></div>
      <Button icon={Trash} disabled>清理记录</Button>
    </div>
  )
  return (
    <ListPanel toolbar={toolbar}>
      <TableLoading kind={recent ? "recent" : "messages"} label={recent ? "正在加载最近消息" : "正在加载消息"} />
    </ListPanel>
  )
}

function DnsLoading({ section }: { section: string }) {
  const zones = section === "#dns"
  const accounts = section === "#dns/accounts"
  return (
    <div className="dns-view">
      <ListPanel toolbar={
        <div className={"dns-toolbar" + (zones ? " dns-zone-toolbar" : accounts ? " dns-account-toolbar" : "")}>
          <ListSearch
            label={zones ? "搜索域名或备注" : accounts ? "搜索账号" : "搜索域名、账号或主机记录"} value=""
            filters={zones ? { label: "搜索和筛选域名", count: 0, open: false } : undefined}
          />
          <Select aria-label={accounts ? "筛选服务商" : "筛选账号"} value="all" items={{ all: accounts ? "全部服务商" : "全部账号" }} disabled />
          {!zones && !accounts && <Select aria-label="筛选结果" value="all" items={{ all: "全部结果" }} disabled />}
          {!accounts && <span className="dns-spacer" />}
          {zones ? (
            <>
              <Button disabled>批量操作<CaretDown size={14} aria-hidden /></Button>
              <ExpirySort />
            </>
          ) : !accounts && <Button icon={ArrowsClockwise} disabled>刷新变更</Button>}
        </div>
      }>
        <TableLoading kind={zones ? "zones" : accounts ? "accounts" : "changes"} label="正在加载 DNS 管理" />
      </ListPanel>
    </div>
  )
}

function MonitorsLoading() {
  return (
    <LayerCard className="monitor-panel">
      <LayerCard.Secondary className="panel-head">
        <h2>监控列表</h2>
        <Link href="/status" variant="current" className="inline-item" target="_blank" rel="noopener noreferrer">
          公开状态页 <ArrowSquareOut size={16} />
        </Link>
      </LayerCard.Secondary>
      <LayerCard.Primary className="flush">
        <MonitorMetrics />
        <div className="monitor-filters">
          <div className="inline-item wrap-items" role="group" aria-hidden>
            {Object.entries({ all: "全部", ...statusLabel }).map(([key, label]) => (
              <Button key={key} size="sm" variant={key === "all" ? "secondary" : "ghost"} disabled>{label}</Button>
            ))}
          </div>
          <Input aria-label="搜索监控" type="search" placeholder="搜索监控名称或地址" disabled />
        </div>
        {[108, 82, 134, 94, 120].map((width) => (
          <div key={width} className="monitor-row" aria-hidden>
            <div><Line width={width} height={23} /><Line width={185} /></div>
            <UptimeLoading />
            <Line width={44} /><Line width={56} /><SkeletonLine className="size-3 rounded-md" />
          </div>
        ))}
        <MonitorFootnote />
      </LayerCard.Primary>
    </LayerCard>
  )
}

function NewMonitorLoading() {
  return (
    <div className="monitor-create">
      <SectionPanel title="检测设置" bodyClassName="guide-panel fields">
        <div className="form-pair">
          <Input label="监控名称" placeholder="例如，个人博客" disabled />
          <Select label="检测类型" items={kindLabel} value="http" disabled />
        </div>
        <Input label="检测地址" placeholder="https://example.com/health" description={httpTargetHint} disabled />
        <Disclosure disabled title="响应检查与证书" />
        <div className="form-pair">
          <FieldLoading label="检测间隔（秒）" />
          <FieldLoading label="超时时间（秒）" />
        </div>
      </SectionPanel>
      <SectionPanel title="通知与维护" bodyClassName="guide-panel fields">
        <FieldLoading label="通知通道" />
        <Disclosure disabled title="故障判定和通知设置" />
        <Disclosure disabled title="维护与静默" />
        <Disclosure disabled title="通知模板" />
      </SectionPanel>
      <SectionPanel title="公开设置" bodyClassName="guide-panel fields">
        <Switch label="在默认状态页公开" checked={false} disabled />
        <p className="muted"><PublicMonitorHint /></p>
      </SectionPanel>
    </div>
  )
}

export function ChannelRows({ kind = "channels" }: { kind?: "channels" | "statusPages" | "tokens" }) {
  const widths = kind === "statusPages" ? [136, 96] : kind === "tokens" ? [112, 78] : [112, 78, 126, 94]
  return widths.map((width) => (
    <div key={width} className="channel-row" aria-hidden>
      <div className="channel-info">
        {kind !== "statusPages" && <SkeletonLine className="h-7 w-7 shrink-0 rounded-md" />}
        <div>
          <Line width={width} />
          <Line width={width + 68} height={kind === "statusPages" ? 33 : 23} />
          {kind === "tokens" && <Line width={width + 24} height={23} />}
        </div>
      </div>
      <div className="actions">
        <ControlLoading width={64} />
        <ControlLoading width={36} />
        <ControlLoading width={36} />
      </div>
    </div>
  ))
}

function ChannelsLoading({ section }: { section: string }) {
  const hooks = section === "#webhooks"
  const statusPages = section === "#monitors/status-pages"
  return (
    <LayerCard>
      <LayerCard.Secondary className={section === "#channels" ? "panel-head channel-toolbar" : "panel-head wrap-items"}>
        {hooks ? <h2>接收外部事件</h2> : statusPages ? (
          <><h2>状态页列表</h2><Button variant="primary" icon={Plus} disabled>新建状态页</Button></>
        ) : (
          <>
            <Input aria-label="搜索通道" type="search" placeholder="搜索通道或备注" disabled />
            <Select aria-label="筛选通道类型" value="all" items={{ all: "全部类型" }} disabled />
            <div className="actions">
              <Button variant="ghost" aria-label="批量启停" disabled>
                <ListChecks size={18} /><span className="bulk-label">批量启停</span>
              </Button>
            </div>
          </>
        )}
      </LayerCard.Secondary>
      <LayerCard.Primary className="flush">
        {hooks && <div className="hook-filter"><Input aria-label="搜索 Webhook" type="search" placeholder="搜索接口或通道" disabled /></div>}
        <ChannelRows kind={statusPages ? "statusPages" : "channels"} />
      </LayerCard.Primary>
    </LayerCard>
  )
}

export function SiteLoading() {
  return (
    <SectionPanel title="网站设置">
      <div className="fields settings" role="status" aria-label="正在加载网站设置" aria-busy="true">
        <div className="site-preview">
          <div className="inline-item">
            <SkeletonLine className="size-10 shrink-0 rounded-lg" />
            <Line width={84} />
          </div>
          <Button icon={UploadSimple} disabled>更换 Logo</Button>
        </div>
        <p className="muted">{siteLogoHint}</p>
        <FieldLoading label="网站名称" description={siteNameHint} />
        <div className="inline-item wrap-items">
          <Button variant="primary" disabled>保存网站设置</Button>
          <Button variant="ghost" disabled>恢复默认</Button>
        </div>
      </div>
    </SectionPanel>
  )
}

function GuideLoading() {
  return (
    <>
      <SectionPanel title="接入示例">
        <FieldLoading label="请求地址" />
        <p>{guideIntro}</p>
        <div className="pending-code">
          {[48, 64, 53, 76, 39, 26].map((width) => <Line width={width + "%"} height={25} key={width} />)}
        </div>
      </SectionPanel>
      <GuideFields />
    </>
  )
}

function Content({ section }: { section: string }) {
  switch (section) {
    case "#overview":
      return <><OverviewLoading /><MessagesLoading recent /></>
    case "#messages":
      return <MessagesLoading />
    case "#monitors":
      return <MonitorsLoading />
    case "#monitors/new":
      return <NewMonitorLoading />
    case "#dns":
    case "#dns/accounts":
    case "#dns/changes":
      return <DnsLoading section={section} />
    case "#monitors/status-pages":
    case "#channels":
    case "#webhooks":
      return <ChannelsLoading section={section} />
    case "#api":
      return <GuideLoading />
    case "#settings":
      return (
        <>
          <SiteLoading />
          <SectionPanel title="全局推送令牌">
            <p className="muted">{pushTokenDescription}</p>
            <div className="inline-item"><Button variant="primary" disabled>生成推送令牌</Button></div>
          </SectionPanel>
          <LayerCard>
            <LayerCard.Secondary className="panel-head wrap-items">
              <h2>应用令牌</h2>
              <div className="actions">
                <RefreshButton variant="ghost" aria-label="刷新令牌使用记录" disabled />
                <Button icon={Plus} disabled>添加令牌</Button>
              </div>
            </LayerCard.Secondary>
            <LayerCard.Primary className="flush"><ChannelRows kind="tokens" /></LayerCard.Primary>
          </LayerCard>
          <GithubPanel loading />
          <StorageLoading />
          <BackupPanel />
        </>
      )
  }
}

function PendingActions({ section }: { section: string }) {
  switch (section) {
    case "#overview": return <OverviewActions />
    case "#monitors/new": return <NewMonitorActions />
    case "#dns":
    case "#dns/accounts": return <PageActions><DirectoryButtons /></PageActions>
    case "#messages": return <MessageActions />
    case "#channels":
    case "#webhooks": return <AddPageAction section={section} />
    case "#api": return <GuideActions />
    default: return null
  }
}

export function PageLoading({ section, label }: { section: string; label: string }) {
  return (
    <div className="page-loading" role="status" aria-label={label} aria-busy="true">
      <PendingActions section={section} />
      <div className="pending-sections" inert><Content section={section} /></div>
    </div>
  )
}
