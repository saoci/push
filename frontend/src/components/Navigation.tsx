import { type ReactNode, useEffect, useRef, useState } from "react"
import { Button, Sidebar, SkeletonLine, useSidebar } from "@cloudflare/kumo"
import { Gear, Globe, House, List, PaperPlaneTilt, Pulse, SignOut, type Icon } from "@phosphor-icons/react"
import { Brand } from "./Brand"
import { ThemePicker } from "./ThemePicker"

type Page = { title: string; hash: string }
type Submenu = { title: string; icon: Icon; links: Page[] }
type Item = (Page & { icon: Icon }) | Submenu

const groups: { label: string; items: Item[] }[] = [
  { label: "", items: [{ title: "概览", icon: House, hash: "#overview" }] },
  {
    label: "运维管理",
    items: [
      {
        title: "服务监控", icon: Pulse,
        links: [
          { title: "监控列表", hash: "#monitors" },
          { title: "添加监控", hash: "#monitors/new" },
          { title: "状态页管理", hash: "#monitors/status-pages" },
        ],
      },
      {
        title: "DNS 管理", icon: Globe,
        links: [
          { title: "域名", hash: "#dns" },
          { title: "服务商", hash: "#dns/accounts" },
          { title: "记录", hash: "#dns/changes" },
        ],
      },
    ],
  },
  {
    label: "消息通知",
    items: [
      {
        title: "推送管理", icon: PaperPlaneTilt,
        links: [
          { title: "消息列表", hash: "#messages" },
          { title: "推送 API", hash: "#api" },
          { title: "Webhook", hash: "#webhooks" },
          { title: "通知通道", hash: "#channels" },
        ],
      },
    ],
  },
]
const settings = { title: "系统设置", icon: Gear, hash: "#settings" }

// A submenu's first link is its landing page and the parent breadcrumb for the others.
const items = [...groups.flatMap((group) => group.items), settings]
export const pages = items.flatMap<Page & { parent?: Page }>((item) => {
  if (!("links" in item)) return [item]
  const [list, ...children] = item.links
  const parent = { title: item.title, hash: list.hash }
  return [parent, ...children.map((page) => ({ ...page, parent }))]
})

const openKey = "gateway.sidebar"
const widthKey = "gateway.sidebar.width"
const minWidth = 180
const maxWidth = 400

function preference(key: string) {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}
function remember(key: string, value: string) {
  try {
    localStorage.setItem(key, value)
  } catch {
    // Navigation still works when browser storage is disabled.
  }
}

export function NavigationProvider({ children }: { children: ReactNode }) {
  const width = Number(preference(widthKey))
  return (
    <Sidebar.Provider
      collapsible="icon"
      resizable
      defaultWidth={width >= minWidth && width <= maxWidth ? width : 240}
      minWidth={minWidth}
      maxWidth={maxWidth}
      mobileBreakpoint={951}
      defaultOpen={preference(openKey) !== "collapsed"}
      onOpenChange={(open) => remember(openKey, open ? "expanded" : "collapsed")}
      animationDuration={180}
    >
      {children}
    </Sidebar.Provider>
  )
}

function containsSection(menu: Submenu, section: string) {
  return menu.links.some((link) => link.hash === section)
}

function LoadingLabel({ title }: { title: string }) {
  return (
    <div className="nav-loading-label" data-label={title}>
      <SkeletonLine minWidth={100} maxWidth={100} className="rounded-full" />
    </div>
  )
}

function NavigationMenus({ renderItem, loading = false }: { renderItem: (page: Item) => ReactNode; loading?: boolean }) {
  return (
    <>
      {groups.map(({ label, items }) => (
        <Sidebar.Group key={label}>
          {label && (
            <Sidebar.GroupLabel>{loading ? <LoadingLabel title={label} /> : label}</Sidebar.GroupLabel>
          )}
          <Sidebar.Menu className="nav-pages">{items.map(renderItem)}</Sidebar.Menu>
        </Sidebar.Group>
      ))}
      <Sidebar.Separator />
      <Sidebar.Menu className="nav-pages">{renderItem(settings)}</Sidebar.Menu>
    </>
  )
}

function NavigationActions({ version, exiting, signout }: Partial<Omit<Props, "section">>) {
  return (
    <div className="nav-actions">
      {version === undefined ? (
        <div className="version"><SkeletonLine className="w-10 rounded-full" /></div>
      ) : <span className="version truncate-text" title={"v" + version}>v{version}</span>}
      <ThemePicker disabled={!signout} />
      <Button
        variant="ghost"
        title={signout ? "退出登录" : undefined}
        shape="square"
        aria-label="退出登录"
        icon={SignOut}
        disabled={!signout}
        loading={exiting}
        onClick={signout}
      />
    </div>
  )
}

// Use Kumo's menu button spacing without mounting interactive controls during login.
const loadingRow = "flex min-h-8.5 items-center gap-3 px-3 font-medium"

export function NavigationLoading({ section }: { section: string }) {
  const { isMobile, state } = useSidebar()
  const collapsed = !isMobile && state === "collapsed"
  function item(page: Item) {
    const submenu = "links" in page
    return (
      <Sidebar.MenuItem key={submenu ? page.title : page.hash}>
        <div className={collapsed ? "grid min-h-8.5 place-items-center" : loadingRow}>
          <SkeletonLine className="size-4 shrink-0 rounded-md" />
          {!collapsed && <LoadingLabel title={page.title} />}
          {!collapsed && submenu && <SkeletonLine className="ml-auto size-3 shrink-0 rounded-full" />}
        </div>
        {!collapsed && submenu && containsSection(page, section) && (
          <Sidebar.MenuSub>
            {page.links.map(({ title, hash }) => (
              <Sidebar.MenuSubItem key={hash} className={loadingRow + " text-sm"}>
                <LoadingLabel title={title} />
              </Sidebar.MenuSubItem>
            ))}
          </Sidebar.MenuSub>
        )}
      </Sidebar.MenuItem>
    )
  }

  return (
    <Sidebar className="console-nav" id="navigation" aria-label="主菜单">
      <Sidebar.Header className="nav-head"><Brand /></Sidebar.Header>
      <Sidebar.Content role="status" aria-label="正在加载导航">
        <div aria-hidden><NavigationMenus renderItem={item} loading /></div>
      </Sidebar.Content>
      <Sidebar.Footer className="nav-foot">
        <NavigationActions />
      </Sidebar.Footer>
    </Sidebar>
  )
}

export function NavigationToggle({ disabled }: { disabled?: boolean }) {
  const { isMobile, openMobile, open } = useSidebar()
  const label = isMobile ? "打开导航" : open ? "收起导航" : "展开导航"
  return (
    <Sidebar.Trigger
      disabled={disabled}
      aria-controls="navigation"
      aria-label={label}
      title={label}
      aria-expanded={isMobile ? openMobile : open}
    >
      <List size={16} />
    </Sidebar.Trigger>
  )
}

interface Props {
  section: string
  version: string
  exiting: boolean
  signout: () => void
}

function NavigationSubmenu({ menu, section }: { menu: Submenu; section: string }) {
  const { title, icon: Icon, links } = menu
  const { isMobile, state, setOpen, setOpenMobile } = useSidebar()
  const active = containsSection(menu, section)
  const [expanded, expand] = useState(active)
  const collapsed = !isMobile && state === "collapsed"
  useEffect(() => {
    if (active) expand(true)
  }, [active, section])

  return (
    <Sidebar.MenuItem>
      <Sidebar.Collapsible
        open={!collapsed && expanded}
        onOpenChange={(next) => {
          if (collapsed && next) setOpen(true)
          expand(next)
        }}
      >
        <Sidebar.CollapsibleTrigger render={
          <Sidebar.MenuButton
            aria-label={title}
            tooltip={isMobile ? undefined : title}
            active={active && (collapsed || !expanded)}
            icon={<Icon size={16} aria-hidden />}
          >
            {title}
            <Sidebar.MenuChevron />
          </Sidebar.MenuButton>
        } />
        <Sidebar.CollapsibleContent aria-label={title}>
          <Sidebar.MenuSub>
            {links.map(({ title, hash }) => (
              <Sidebar.MenuSubButton
                key={hash}
                href={hash}
                active={section === hash}
                aria-current={section === hash ? "page" : undefined}
                onClick={() => setOpenMobile(false)}
              >
                {title}
              </Sidebar.MenuSubButton>
            ))}
          </Sidebar.MenuSub>
        </Sidebar.CollapsibleContent>
      </Sidebar.Collapsible>
    </Sidebar.MenuItem>
  )
}

export function Navigation({ section, version, exiting, signout }: Props) {
  const { isMobile, setOpenMobile, width, isResizing } = useSidebar()
  const savedWidth = useRef(width)
  // Save once per drag, or immediately after a keyboard resize.
  useEffect(() => {
    if (isResizing || width === savedWidth.current) return
    savedWidth.current = width
    remember(widthKey, String(width))
  }, [isResizing, width])
  useEffect(() => {
    setOpenMobile(false)
  }, [section, isMobile, setOpenMobile])
  function item(page: Item) {
    if ("links" in page) return <NavigationSubmenu menu={page} section={section} key={page.title} />
    const { title, icon: Icon, hash } = page
    return (
      <Sidebar.MenuButton
        key={hash}
        active={section === hash}
        aria-current={section === hash ? "page" : undefined}
        aria-label={title}
        tooltip={isMobile ? undefined : title}
        icon={<Icon size={16} aria-hidden />}
        onClick={() => {
          setOpenMobile(false)
          location.hash = hash
        }}
      >
        {title}
      </Sidebar.MenuButton>
    )
  }

  return (
    <Sidebar className="console-nav" id="navigation" aria-label="主菜单">
      <Sidebar.Header className="nav-head">
        <Brand />
        {isMobile && <Sidebar.Close aria-label="关闭导航" />}
      </Sidebar.Header>
      <Sidebar.Content>
        <NavigationMenus renderItem={item} />
      </Sidebar.Content>
      <Sidebar.Footer className="nav-foot" style={isResizing ? { transition: "none" } : undefined}>
        <NavigationActions version={version} exiting={exiting} signout={signout} />
      </Sidebar.Footer>
      {!isMobile && <Sidebar.ResizeHandle aria-label="调整导航栏宽度" />}
    </Sidebar>
  )
}
