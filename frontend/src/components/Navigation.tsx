import { type CSSProperties, type ReactNode, useEffect } from "react"
import { Button, Sidebar, useSidebar } from "@cloudflare/kumo"
import { Pulse, Clock, Code, Gear, Globe, House, List, SignOut, Stack, WebhooksLogo } from "@phosphor-icons/react"
import { Brand } from "./Brand"
import { ThemePicker } from "./ThemePicker"

export const pages = [
  { title: "概览", icon: House, hash: "#overview" },
  { title: "服务监控", icon: Pulse, hash: "#monitors" },
  { title: "DNS 管理", icon: Globe, hash: "#dns" },
  { title: "推送通道", icon: Stack, hash: "#channels" },
  { title: "消息记录", icon: Clock, hash: "#messages" },
  { title: "Webhook", icon: WebhooksLogo, hash: "#webhooks" },
  { title: "API 接入", icon: Code, hash: "#api" },
  { title: "设置", icon: Gear, hash: "#settings" },
]

const preference = "gateway.sidebar"
function initialOpen() {
  try {
    return localStorage.getItem(preference) !== "collapsed"
  } catch {
    return true
  }
}
function remember(open: boolean) {
  try {
    localStorage.setItem(preference, open ? "expanded" : "collapsed")
  } catch {
    // Navigation still works when browser storage is disabled.
  }
}

export function NavigationProvider({ children }: { children: ReactNode }) {
  // Leave mobile open/close state to Kumo, independently of the desktop preference.
  return (
    <Sidebar.Provider
      collapsible="icon"
      mobileBreakpoint={951}
      defaultOpen={initialOpen()}
      onOpenChange={remember}
      style={{ "--sidebar-width": "222px" } as CSSProperties}
      animationDuration={180}
    >
      {children}
    </Sidebar.Provider>
  )
}

export function NavigationToggle() {
  const { isMobile, openMobile, open } = useSidebar()
  const label = isMobile ? "打开导航" : open ? "收起导航" : "展开导航"
  return (
    <Sidebar.Trigger
      aria-controls="navigation"
      aria-label={label}
      title={label}
      aria-expanded={isMobile ? openMobile : open}
    >
      {isMobile ? <List size={20} /> : undefined}
    </Sidebar.Trigger>
  )
}

interface Props {
  page: number
  connected: boolean
  error: string
  version: string
  exiting: boolean
  signout: () => void
}

export function Navigation({ page, connected, error, version, exiting, signout }: Props) {
  const { isMobile, setOpenMobile } = useSidebar()
  useEffect(() => {
    setOpenMobile(false)
  }, [page, isMobile, setOpenMobile])
  return (
    <Sidebar className="console-nav" id="navigation" aria-label="主菜单">
      <Sidebar.Header className="nav-head">
        <Brand />
        {isMobile && <Sidebar.Close aria-label="关闭导航" />}
      </Sidebar.Header>
      <Sidebar.Content>
        <Sidebar.Menu className="nav-pages">
          {pages.map(({ title, icon: Icon, hash }, i) => (
            <Sidebar.MenuButton
              key={hash}
              active={page === i}
              aria-current={page === i ? "page" : undefined}
              aria-label={title}
              tooltip={isMobile ? undefined : title}
              icon={<Icon size={17} aria-hidden />}
              onClick={() => {
                setOpenMobile(false)
                location.hash = hash
              }}
            >
              {title}
            </Sidebar.MenuButton>
          ))}
        </Sidebar.Menu>
      </Sidebar.Content>
      <Sidebar.Footer className="nav-foot">
        <div className="nav-status">
          <span className="inline-item">
            <span className={error ? "dot failed" : connected ? "dot success" : "dot"} />
            {error ? "连接异常" : connected ? "服务正常" : "连接中"}
          </span>
          <span className="version truncate-text" title={"v" + version}>v{version}</span>
        </div>
        <div className="nav-actions">
          <ThemePicker />
          <Button
            title="退出登录"
            shape="square"
            aria-label="退出登录"
            icon={SignOut}
            loading={exiting}
            onClick={signout}
          />
        </div>
      </Sidebar.Footer>
    </Sidebar>
  )
}
