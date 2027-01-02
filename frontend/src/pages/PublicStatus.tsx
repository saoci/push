import { useContext, useEffect, useLayoutEffect, useMemo, useState } from "react"
import { Button, Collapsible, Input, RefreshButton } from "@cloudflare/kumo"
import { CaretDown, CheckCircle, ClockCountdown, MagnifyingGlass, PauseCircle, Pulse, WarningCircle, Wrench } from "@phosphor-icons/react"
import { useRemote } from "../api"
import { Brand, defaultLogo, defaultSite, SiteContext } from "../components/Brand"
import { Alert } from "../components/Common"
import { RowLoading } from "../components/Loading"
import { ThemePicker } from "../components/ThemePicker"
import { UptimeBar, useHistoryLength } from "../components/UptimeBar"
import { kindLabel, statusLabel, uptime, type MonitorStatus, type PublicMonitor } from "../monitors"
import { statusPath, type Announcement, type PublicStatusData } from "../statusPages"

const states = ["up", "down", "maintenance", "paused", "unknown"] as const
const kinds = ["http", "tcp", "heartbeat"] as const
const icons = { up: CheckCircle, down: WarningCircle, maintenance: Wrench, paused: PauseCircle, unknown: ClockCountdown }

function Notices({ announcements, at }: { announcements: Announcement[]; at: number }) {
  // The API clock determines visibility. Remove a notice between refreshes
  // without assuming that the visitor's device clock matches the server.
  const [now, setNow] = useState(at)
  useEffect(() => {
    const boundaries = announcements.flatMap(({ start, end }) => [start, end])
    const next = Math.min(...boundaries.filter((t): t is number => t != null && t > now))
    if (!Number.isFinite(next)) return
    const tick = Math.min(next, now + 86400)
    const timer = window.setTimeout(() => setNow(tick), (tick - now) * 1000)
    return () => window.clearTimeout(timer)
  }, [announcements, now])
  const visible = announcements.filter(({ start, end }) =>
    (start == null || start <= now) && (end == null || now < end),
  )
  if (!visible.length) return null
  return (
    <aside className="status-notices" aria-label="维护公告">
      {visible.map(({ title, content }, index) => (
        <section key={index}>
          <h2>{title}</h2>
          <p>{content}</p>
        </section>
      ))}
    </aside>
  )
}

function summarize(items: PublicMonitor[]) {
  const counts = { up: 0, down: 0, maintenance: 0, paused: 0, unknown: 0 }
  const custom = new Map<string, PublicMonitor[]>()
  const byKind: Record<PublicMonitor["kind"], PublicMonitor[]> = { http: [], tcp: [], heartbeat: [] }
  for (const item of items) {
    counts[item.status]++
    if (!item.group) {
      byKind[item.kind].push(item)
      continue
    }
    const group = custom.get(item.group)
    if (group) group.push(item)
    else custom.set(item.group, [item])
  }
  const groups = [
    ...Array.from(custom, ([title, rows]) => ({ key: "group:" + title, title, rows })),
    ...kinds.map((kind) => ({ key: kind, title: kindLabel[kind], rows: byKind[kind] })),
  ]
  return { counts, groups }
}

function Services({ items, at, announcements }: PublicStatusData) {
  const [search, setSearch] = useState("")
  const [selected, select] = useState<MonitorStatus[]>([])
  const [closed, setClosed] = useState(() => new Set<string>())
  const [filteredClosed, setFilteredClosed] = useState(() => new Set<string>())
  const length = useHistoryLength()
  const query = search.trim().toLowerCase()
  const filtering = !!query || selected.length > 0
  const collapsed = filtering ? filteredClosed : closed
  const setCollapsed = filtering ? setFilteredClosed : setClosed
  const { counts, groups } = useMemo(() => summarize(items), [items])
  const matches = groups.map(({ key, title, rows }) => ({
    key,
    title,
    rows: !filtering ? rows : rows.filter((item) =>
      (!selected.length || selected.includes(item.status)) &&
      (item.name.toLowerCase().includes(query) || title.toLowerCase().includes(query)),
    ),
  })).filter(({ rows }) => rows.length)
  const count = matches.reduce((n, group) => n + group.rows.length, 0)
  const allOpen = matches.every(({ key }) => !collapsed.has(key))

  function filter(text: string, statuses: MonitorStatus[]) {
    setSearch(text)
    select(statuses)
    setFilteredClosed(new Set())
  }

  function toggle(key: string, open: boolean) {
    const next = new Set(collapsed)
    if (open) next.delete(key)
    else next.add(key)
    setCollapsed(next)
  }

  function toggleAll() {
    setCollapsed(allOpen ? new Set(matches.map(({ key }) => key)) : new Set())
  }

  const notices = announcements?.length > 0 && <Notices key={at} at={at} announcements={announcements} />
  if (!items.length) return (
    <>
      {notices}
      <div className="status-empty" role="status">
        <Pulse size={30} aria-hidden />
        暂无公开服务
      </div>
    </>
  )

  return (
    <>
      <p className="muted" role="status">
        {counts.down ? `${counts.down} 项服务发生故障` :
          counts.up === items.length ? "所有服务运行正常" : `${counts.up} 项服务运行正常`}
        {" · 共 "}{items.length} 项服务
      </p>
      {notices}
      <div className="status-filters" role="group" aria-label="按状态筛选">
        {states.map((status) => {
          const checked = selected.includes(status)
          return (
            <Button
              key={status}
              variant="ghost"
              data-status={status}
              aria-pressed={checked}
              onClick={() => filter(search, checked ? selected.filter((v) => v !== status) : [...selected, status])}
            >
              {statusLabel[status]}
              <strong>{counts[status]}</strong>
            </Button>
          )
        })}
      </div>
      <div className="status-tools">
        <div className="status-search">
          <MagnifyingGlass size={17} aria-hidden />
          <Input
            size="lg"
            type="search"
            placeholder="搜索服务或分组"
            aria-label="搜索服务或分组"
            value={search}
            onChange={(e) => filter(e.target.value, selected)}
          />
        </div>
        {matches.length > 1 && (
          <Button variant="ghost" size="sm" onClick={toggleAll}>
            {allOpen ? "全部收起" : "全部展开"}
          </Button>
        )}
      </div>
      {filtering && (
        <div className="status-selection">
          <span role="status">已筛选出 {count} 项服务</span>
          <Button variant="ghost" size="sm" onClick={() => filter("", [])}>清除筛选</Button>
        </div>
      )}
      {!count && <div className="status-empty">没有符合条件的服务</div>}
      {matches.map(({ key, title, rows: group }) => {
        return (
          <Collapsible.Root
            className="status-section"
            key={key}
            open={!collapsed.has(key)}
            onOpenChange={(open) => toggle(key, open)}
          >
            <h2>
              <Collapsible.Trigger className="status-toggle">
                <CaretDown size={16} aria-hidden />
                {title}
                <span className="muted">{group.length} 项服务</span>
              </Collapsible.Trigger>
            </h2>
            <Collapsible.Panel className="status-services">
              {group.map((item, i) => {
                const Icon = icons[item.status]
                return (
                  <article key={item.name + ":" + i} data-status={item.status}>
                    <div className="status-service">
                      <Icon size={17} aria-hidden />
                      <h3>{item.name}</h3>
                      <span className="status-rate">24 小时 {uptime(item.day)}</span>
                      <span>{statusLabel[item.status]}</span>
                    </div>
                    <UptimeBar name={item.name} days={item.days} at={at} />
                  </article>
                )
              })}
              <div className="status-range">
                <span>{length - 1} 天前</span>
                <span>今天</span>
              </div>
            </Collapsible.Panel>
          </Collapsible.Root>
        )
      })}
      {count > 0 && (
        <footer>
          <span>每日检测 · UTC</span>
          <span data-condition="up">全部成功</span>
          <span data-condition="mixed">部分失败</span>
          <span data-condition="down">全部失败</span>
          <span data-condition="empty">无记录</span>
        </footer>
      )}
    </>
  )
}

export default function PublicStatus() {
  const route = /^\/status(?:\/([a-z0-9](?:[a-z0-9-]{0,46}[a-z0-9])?))?\/?$/.exec(location.pathname)
  if (!route) return (
    <div className="public-status">
      <main>
        <h1>服务状态</h1>
        <Alert text="状态页地址无效，请检查链接。" />
      </main>
    </div>
  )
  const path = statusPath(route[1] ?? "").slice(1)
  return <StatusPage key={path} path={path} />
}

function StatusPage({ path }: { path: string }) {
  const [revision, refresh] = useState(0)
  const { data, error, loading } = useRemote<PublicStatusData>(path, revision)
  const site = useContext(SiteContext).site ?? defaultSite
  // useRemote retains its last snapshot on error. A page may just have
  // been unpublished, so hide its metadata as well as its services.
  const page = error ? undefined : data
  const title = page?.title || "服务状态"
  const logo = page?.logo || site.logo
  useLayoutEffect(() => {
    const icon = document.querySelector<HTMLLinkElement>('link[rel="icon"]')
    document.title = site.name + " · " + title
    if (icon) icon.href = logo || defaultLogo
    return () => {
      document.title = site.name + " · 服务状态"
      if (icon) icon.href = site.logo || defaultLogo
    }
  }, [site, title, logo])
  const reload = () => refresh((n) => n + 1)
  useEffect(() => {
    function visible() {
      if (!document.hidden) reload()
    }
    const timer = window.setInterval(visible, 30000)
    document.addEventListener("visibilitychange", visible)
    return () => {
      window.clearInterval(timer)
      document.removeEventListener("visibilitychange", visible)
    }
  }, [])

  return (
    <div className="public-status">
      <header>
        <div>
          <Brand preview={{ name: site.name, logo }} />
          {page && <time dateTime={new Date(page.at * 1000).toISOString()}>更新于 {new Date(page.at * 1000).toLocaleTimeString("zh-CN", { hour12: false })}</time>}
          <ThemePicker />
          <RefreshButton aria-label="刷新服务状态" title="每 30 秒自动刷新" loading={loading} onClick={reload} />
        </div>
      </header>
      <main>
        <h1>{title}</h1>
        {error ? (
          <div className="status-error">
            <Alert text={"暂时无法获取服务状态。" + error} />
            <Button onClick={reload} disabled={loading}>重新加载</Button>
          </div>
        ) : !page ? (
          <RowLoading label="正在加载服务状态" rows={3} />
        ) : (
          <Services {...page} />
        )}
      </main>
    </div>
  )
}
