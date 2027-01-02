import { act, lazy, Suspense, useState, type ReactNode } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest"
import { Toasty } from "@cloudflare/kumo"
import type { Channel, Hook, Member, Message } from "../src/api"
import type { Monitor } from "../src/monitors"
import { GroupFields, ChannelFields, channelValues } from "../src/components/ChannelFields"
import { HistoryFilters, appendFilters, emptyFilters } from "../src/components/HistoryFilters"
import { MessageTemplates, messageFields } from "../src/components/MessageTemplates"
import { MessageBody } from "../src/components/MessageBody"
import { Composer, PendingSend } from "../src/components/Composer"
import { ShareLifetime, Sharing } from "../src/components/Sharing"
import { Backup } from "../src/components/Backup"
import { Navigation, NavigationLoading, NavigationProvider, pages } from "../src/components/Navigation"
import { PageActions, PageLayout } from "../src/components/PageHeader"
import { MessagesLoading, PageLoading } from "../src/components/PageLoading"
import { PublicStatusLoading } from "../src/components/PublicStatusLoading"
import { ChannelStats } from "../src/components/ChannelStats"
import { TableLoading } from "../src/components/TableLoading"
import { Brand, SiteContext, useSiteTitle } from "../src/components/Brand"
import { notify, toasts } from "../src/components/Common"
import { SiteSettings } from "../src/components/SiteSettings"
import { MonitorForm } from "../src/components/MonitorForm"
import NewMonitor from "../src/pages/NewMonitor"
import { SecretField } from "../src/components/Secrets"
import { BatchDialog, BatchState } from "../src/components/BatchDetails"
import { trendSeries } from "../src/components/Trend"
import Overview from "../src/pages/Overview"
import Messages from "../src/pages/Messages"
import { hookPresets, sampleFor } from "../src/pages/hookPresets"

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
const channel: Channel = {
  id: 3, name: "值班", kind: "websocket", members: [], enabled: true,
  is_default: false, note: "", created_at: 0, has_token: false, signed: false,
  config: {
    server: "", port: 0, tls: "", username: "", from: "", app_id: "", agent_id: "",
    template_id: "", region: "", client: "", template: null, receipt: null, http: null,
  },
}
let root: Root
let container: HTMLElement

beforeEach(() => {
  container = document.createElement("section")
  document.body.append(container)
  root = createRoot(container)
})
afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
})
async function mount(element: ReactNode) {
  await act(() => root.render(element))
}

async function changeInput(input: HTMLInputElement, value: string) {
  await act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value)
    input.dispatchEvent(new Event("input", { bubbles: true }))
  })
}

describe("控制台导航", () => {
  // Kumo's sidebar observes its scroll area. jsdom lacks layout and Web Animations.
  const animations = Object.getOwnPropertyDescriptor(Element.prototype, "getAnimations")
  const menu = (
    <NavigationProvider>
      <Navigation section="#dns" version="0.3.0" exiting={false} signout={vi.fn()} />
    </NavigationProvider>
  )
  const sidebar = () => container.querySelector("aside")!
  const handle = () => container.querySelector<HTMLButtonElement>('[aria-label="调整导航栏宽度"]')!

  beforeEach(() => {
    if (!animations) Object.defineProperty(Element.prototype, "getAnimations", { configurable: true, value: () => [] })
    vi.stubGlobal("ResizeObserver", class {
      observe() {}
      unobserve() {}
      disconnect() {}
    })
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: window.innerWidth <= 950 && query === "(max-width: 950px)",
      addEventListener() {},
      removeEventListener() {},
    }))
  })
  afterEach(async () => {
    await mount(null)
    if (!animations) Reflect.deleteProperty(Element.prototype, "getAnimations")
    vi.unstubAllGlobals()
    localStorage.removeItem("gateway.sidebar")
    localStorage.removeItem("gateway.sidebar.width")
  })

  test("监控、DNS 和推送使用子导航，保留既有地址，系统设置独立排在最后", async () => {
    await mount(menu)
    const groups = [...container.querySelectorAll('[data-sidebar="group"]')]
    expect(groups.map((g) => g.textContent)).toEqual([
      "概览", "运维管理服务监控监控列表添加监控状态页管理DNS 管理域名服务商记录", "消息通知推送管理消息列表推送 APIWebhook通知通道",
    ])
    expect(container.querySelector('[aria-current="page"]')?.textContent).toBe("域名")
    const items = container.querySelectorAll('[data-sidebar="content"] [data-sidebar="menu-button"]')
    expect([...items].map((item) => item.textContent)).toEqual([
      "概览", "服务监控", "DNS 管理", "推送管理", "系统设置",
    ])
    expect(container.querySelector('[data-sidebar="footer"] [aria-label="系统设置"]')).toBeNull()
    expect(pages.map((p) => p.hash)).toEqual([
      "#overview", "#monitors", "#monitors/new", "#monitors/status-pages", "#dns", "#dns/accounts", "#dns/changes",
      "#messages", "#api", "#webhooks", "#channels", "#settings",
    ])
  })

  test.each([
    ["#monitors", "服务监控", "监控列表"],
    ["#monitors/new", "服务监控", "添加监控"],
    ["#monitors/status-pages", "服务监控", "状态页管理"],
    ["#dns", "DNS 管理", "域名"],
    ["#dns/accounts", "DNS 管理", "服务商"],
    ["#dns/changes", "DNS 管理", "记录"],
    ["#messages", "推送管理", "消息列表"],
    ["#api", "推送管理", "推送 API"],
    ["#webhooks", "推送管理", "Webhook"],
    ["#channels", "推送管理", "通知通道"],
  ])("直接打开 %s 时展开%s并选中%s", async (hash, title, label) => {
    await mount(
      <NavigationProvider>
        <Navigation section={hash} version="0.3.0" exiting={false} signout={vi.fn()} />
      </NavigationProvider>,
    )
    const trigger = sidebar().querySelector<HTMLButtonElement>('button[aria-label="' + title + '"]')!
    const panel = document.getElementById(trigger.getAttribute("aria-controls")!)!
    expect(trigger.getAttribute("aria-expanded")).toBe("true")
    expect(panel.hasAttribute("inert")).toBe(false)
    expect(sidebar().querySelectorAll('[aria-current="page"]')).toHaveLength(1)
    const link = panel.querySelector('a[aria-current="page"]')!
    expect(link.textContent).toBe(label)
    expect(link.getAttribute("href")).toBe(hash)
    const page = pages.find((p) => p.hash === hash)!
    expect(page.parent?.title ?? page.title).toBe(title)
    if (page.parent) expect(panel.querySelector("a")?.getAttribute("href")).toBe(page.parent.hash)
    await act(() => trigger.click())
    expect(panel.hasAttribute("inert")).toBe(true)
    await act(() => trigger.click())
    expect(panel.hasAttribute("inert")).toBe(false)
  })

  test("会话加载期间保留禁用的侧栏按钮，菜单和版本使用骨架，宽度保持不变", async () => {
    localStorage.setItem("gateway.sidebar.width", "310")
    await mount(<NavigationProvider><NavigationLoading section="#dns" /></NavigationProvider>)
    expect(sidebar().style.width).toBe("310px")
    expect(sidebar().querySelector('[role="status"]')?.getAttribute("aria-label")).toBe("正在加载导航")
    expect(sidebar().querySelector('[role="status"] :is(button, a)')).toBeNull()
    expect(sidebar().querySelectorAll('.nav-actions button:disabled')).toHaveLength(2)
    expect(sidebar().querySelector('.nav-actions button:not(:disabled), .nav-actions button .skeleton-line')).toBeNull()
    expect(sidebar().querySelectorAll('.nav-actions .skeleton-line')).toHaveLength(1)
    await mount(menu)
    expect(sidebar().style.width).toBe("310px")
    expect(sidebar().querySelector('[role="status"]')).toBeNull()
    expect(sidebar().querySelector('[aria-current="page"]')?.textContent).toBe("域名")
  })

  test.each(pages.map((page) => page.hash))(
    "直接打开 %s 时骨架与菜单的分组、分隔线和可见子项一致",
    async (section) => {
      const parts = ["group", "group-label", "menu-item", "menu-sub-item", "separator"]
        .map((part) => `[data-sidebar="${part}"]`).join(", ")
      function structure() {
        return [...sidebar().querySelectorAll<HTMLElement>(parts)]
          .filter((node) => !node.closest("[inert]"))
          .map((node) => node.dataset.sidebar)
      }
      await mount(<NavigationProvider><NavigationLoading section={section} /></NavigationProvider>)
      const skeleton = structure()
      await mount(
        <NavigationProvider>
          <Navigation section={section} version="0.3.0" exiting={false} signout={vi.fn()} />
        </NavigationProvider>,
      )
      expect(skeleton).toEqual(structure())
    },
  )

  test("收起的侧栏骨架仅为每个主菜单项保留一个图标", async () => {
    localStorage.setItem("gateway.sidebar", "collapsed")
    await mount(<NavigationProvider><NavigationLoading section="#channels" /></NavigationProvider>)
    expect(sidebar().dataset.state).toBe("collapsed")
    expect(sidebar().querySelector('[data-sidebar="menu-sub"]')).toBeNull()
    const icons = sidebar().querySelectorAll(".nav-pages .skeleton-line").length
    await mount(menu)
    expect(icons).toBe(sidebar().querySelectorAll('[data-sidebar="menu-button"]').length)
  })

  test("拖动时更新宽度，松手后记住宽度，越过最小宽度可以收起再展开", async () => {
    await mount(menu)
    expect(sidebar().style.width).toBe("240px")
    // jsdom doesn't compute layout. Kumo reads the rail's width at pointer-down.
    const rail = sidebar()
    rail.getBoundingClientRect = () => new DOMRect(0, 0, parseFloat(rail.style.width), 720)
    const pointer = async (type: string, clientX: number) => {
      await act(() => handle().dispatchEvent(new PointerEvent(type, { clientX, bubbles: true })))
    }
    await pointer("pointerdown", 238)
    await pointer("pointermove", 308)
    expect(sidebar().style.width).toBe("310px")
    expect(localStorage.getItem("gateway.sidebar.width")).toBeNull()
    await pointer("pointermove", 150)
    expect(sidebar().dataset.state).toBe("collapsed")
    await pointer("pointermove", 298)
    expect(sidebar().dataset.state).toBe("expanded")
    await pointer("pointerup", 298)
    expect(localStorage.getItem("gateway.sidebar.width")).toBe("300")
    await mount(null)
    await mount(menu)
    expect(sidebar().style.width).toBe("300px")
  })

  test("键盘可以收起和调整导航宽度，异常的历史宽度不会挤压页面", async () => {
    localStorage.setItem("gateway.sidebar.width", "9999")
    await mount(menu)
    expect(sidebar().style.width).toBe("240px")
    const press = async (key: string) => {
      await act(() => handle().dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true })))
    }
    await press("End")
    expect(sidebar().style.width).toBe("400px")
    await press("ArrowLeft")
    expect(localStorage.getItem("gateway.sidebar.width")).toBe("390")
    await press("Home")
    expect(sidebar().dataset.state).toBe("collapsed")
    await press("ArrowRight")
    expect(sidebar().style.width).toBe("180px")
  })

  test("手机使用抽屉，不显示桌面宽度手柄", async () => {
    vi.stubGlobal("innerWidth", 375)
    await mount(menu)
    expect(container.querySelector('nav[data-mobile="true"]')).not.toBeNull()
    expect(handle()).toBeNull()
  })
})

describe("页面加载骨架", () => {
  test.each(pages.map(({ hash }) => hash))("%s 在检查会话时保留当前布局，不提供可操作的占位项", async (section) => {
    await mount(
      <PageLayout label="控制台">
        <PageLoading section={section} label="正在检查登录状态" />
      </PageLayout>,
    )
    const loading = container.querySelector('[role="status"][aria-label="正在检查登录状态"]')!
    expect(loading.querySelector(".skeleton-line")).not.toBeNull()
    expect(loading.querySelector(".pending-sections[inert]")).not.toBeNull()
    expect(container.querySelector(".page-actions .skeleton-line, .page-actions .pending-control")).toBeNull()
    expect(container.querySelector(".page-actions button:not(:disabled):not([aria-disabled=true])")).toBeNull()
    expect(loading.querySelector("button:not(:disabled):not([aria-disabled=true])")).toBeNull()
    expect(loading.textContent).not.toContain("正在检查登录状态")
  })

  test.each([
    ["recent", ["消息标题", "通知通道", "状态", "发送时间", ""]],
    ["messages", ["消息标题", "通知通道", "状态", "发送时间", ""]],
    ["zones", ["域名", "服务商 / 账号", "分组", "到期时间", "记录数", ""]],
    ["accounts", ["账号", "服务商", "域名数", "通知", "上次同步", "操作"]],
    ["changes", ["时间", "域名", "操作", "结果", "通知", "操作详情"]],
  ] as const)("%s 加载时直接显示列名，只给数据行占位", async (kind, titles) => {
    await mount(<TableLoading kind={kind} label="加载中" />)
    expect(Array.from(container.querySelectorAll("thead th"), (th) => th.textContent)).toEqual(titles)
    expect(container.querySelector("thead .skeleton-line")).toBeNull()
    expect(container.querySelectorAll("tbody tr:first-child td")).toHaveLength(titles.length)
    expect(container.querySelector("tbody .skeleton-line")).not.toBeNull()
  })

  test("按批次查看消息时加载表头同步改为投递目标", async () => {
    await mount(<TableLoading kind="messages" grouped label="加载中" />)
    expect(container.querySelector("th:nth-child(2)")?.textContent).toBe("投递目标")
  })

  test("模板加载时保留选择标签和当前草稿对应的新建按钮", async () => {
    vi.stubGlobal("fetch", () => new Promise<Response>(() => {}))
    const draft = { ...messageFields({ content: "部署完成" }), channels: [], to: "" }
    await mount(<MessageTemplates draft={draft} queued={false} busy={false} lock={vi.fn()} apply={vi.fn()} send={vi.fn()} />)
    expect(container.textContent).toContain("选择模板")
    expect(container.querySelector("button:disabled")?.textContent).toBe("从草稿新建")
    expect(container.textContent).not.toContain("暂无模板")
  })

  test("批次详情加载时直接显示已知编号和统计标签", async () => {
    await mount(
      <BatchDialog uuid="batch-123" loading error="" refresh={vi.fn()} open={vi.fn()} close={vi.fn()} inspect={vi.fn()} />,
    )
    const dialog = document.querySelector('[role="dialog"]')!
    expect(dialog.textContent).toContain("批次 UUID")
    expect(dialog.textContent).toContain("batch-123")
    expect(dialog.textContent).toContain("未确认成功")
    expect(dialog.querySelector('[aria-label="正在加载批次"] .skeleton-line')).not.toBeNull()
  })

  test("通道统计请求未返回时也显示统计说明与列名", async () => {
    vi.stubGlobal("fetch", () => new Promise<Response>(() => {}))
    await mount(<ChannelStats dates={[new Date(0), new Date(86400000)]} revision={0} />)
    expect(container.textContent).toContain("只统计已完成的投递")
    expect(Array.from(container.querySelectorAll("thead th"), (th) => th.textContent))
      .toEqual(["通道", "总量", "成功率", "失败率", "平均耗时"])
    expect(container.querySelector("tbody .skeleton-line")).not.toBeNull()
  })

  test.each([
    ["#monitors", "运行正常", "24 小时可用率", "灰色表示无记录"],
    ["#monitors/new", "监控名称", "检测类型", "检测地址", "检测间隔（秒）", "通知通道", "仅控制默认页"],
    ["#api", "请求地址", "推送字段", "render_mode", "failure_kind"],
    ["#settings", "网站名称", "建议使用正方形图片", "显示在登录页", "GitHub 登录", "记录保留天数", "配置备份与恢复"],
  ])("%s 直接显示固定标签和说明", async (section, ...labels) => {
    await mount(<PageLoading section={section} label="加载中" />)
    for (const label of labels) expect(container.textContent).toContain(label)
    expect(container.querySelector("dt .skeleton-line, h2 .skeleton-line")).toBeNull()
  })

  test("概览保留两张趋势卡，最近消息单独加载时不重复渲染趋势", async () => {
    await mount(<PageLoading section="#overview" label="正在加载概览" />)
    expect(container.querySelectorAll(".overview-trends .trend-plot")).toHaveLength(2)
    expect(Array.from(container.querySelectorAll(".metrics .metric"), (item) => item.textContent))
      .toEqual(["推送总量", "成功", "失败", "检测次数", "可用率", "失败次数"])
    expect(container.querySelectorAll(".metric .skeleton-line")).toHaveLength(6)
    expect(container.querySelectorAll(".messages tbody tr")).toHaveLength(5)
    await mount(<MessagesLoading recent />)
    expect(container.querySelector(".overview-trends")).toBeNull()
    expect(container.querySelectorAll(".messages tbody tr")).toHaveLength(5)
  })

  test("切页时同步更新真实按钮和表格骨架，表单沿用双列分组", async () => {
    const render = (section: string) => mount(
      <PageLayout label="控制台"><PageLoading section={section} label="加载中" /></PageLayout>,
    )
    await render("#dns")
    const buttons = () => Array.from(container.querySelectorAll(".page-actions button:disabled"), (b) => b.textContent)
    expect(buttons()).toEqual(["添加账号", "同步域名"])
    expect(container.querySelector(".dns-toolbar")?.textContent).toContain("批量操作")
    expect(container.querySelector('.dns-toolbar input[type="search"]:disabled')).not.toBeNull()
    expect(container.querySelector(".dns-zones th .dns-expiry-sort:disabled")).not.toBeNull()
    expect(container.querySelectorAll(".dns-zones th")).toHaveLength(6)
    await render("#dns/changes")
    expect(container.querySelector(".page-actions")?.childElementCount).toBe(0)
    expect(container.querySelector(".dns-toolbar")?.textContent).toContain("刷新变更")
    expect(container.querySelector('.dns-toolbar input[type="search"]:disabled')).not.toBeNull()
    expect(container.querySelectorAll(".dns-history th")).toHaveLength(6)
    await render("#monitors/new")
    expect(buttons()).toEqual(["取消", "创建监控"])
    expect(container.querySelector("table")).toBeNull()
    expect(container.querySelectorAll(".form-pair")).toHaveLength(2)
    expect(Array.from(container.querySelectorAll("h2"), (h) => h.textContent))
      .toEqual(["检测设置", "通知与维护", "公开设置"])
  })

  test.each([
    ["#overview", "统计时段", "刷新"],
    ["#messages", "发送消息", "清理记录"],
    ["#channels", "添加通道", "批量启停"],
    ["#webhooks", "添加 Webhook"],
    ["#monitors/status-pages", "新建状态页"],
    ["#settings", "更换 Logo", "保存网站设置", "恢复默认", "添加令牌", "保存设置", "导出备份", "导入备份"],
    ["#api", "选择接入示例"],
  ])("%s 加载时直接显示固定按钮", async (section, ...labels) => {
    await mount(<PageLayout label="控制台"><PageLoading section={section} label="加载中" /></PageLayout>)
    const buttons = [...container.querySelectorAll('button:disabled, button[aria-disabled="true"]')]
    for (const label of labels) {
      expect(buttons.some((b) => b.textContent === label || b.getAttribute("aria-label") === label)).toBe(true)
    }
  })

  test("公开状态页保留刷新、外观和状态筛选按钮，仅统计值使用占位", async () => {
    await mount(<PublicStatusLoading />)
    expect(container.querySelectorAll("header button:disabled")).toHaveLength(2)
    expect(container.querySelectorAll(".status-filters button:disabled strong .skeleton-line")).toHaveLength(5)
    expect(container.querySelector(".status-filters")?.textContent).toContain("正常")
    expect(container.querySelector(".status-search input:disabled")?.getAttribute("placeholder")).toBe("搜索服务或分组")
    expect(container.querySelector(".status-range")?.textContent).toContain("今天")
    expect(container.querySelector(".status-rate")?.textContent).toContain("24 小时")
    expect(container.querySelector("footer")?.textContent).toContain("每日检测 · UTC")
  })

  test("解析记录骨架的可选列与服务商能力一致", async () => {
    await mount(<TableLoading kind="records" label="加载中" />)
    expect(Array.from(container.querySelectorAll("th"), (th) => th.textContent))
      .toEqual(["", "主机记录", "类型", "记录值", "TTL", "操作"])
    expect(container.querySelector('thead [role="checkbox"][aria-label="选择本页可编辑记录"]')?.getAttribute("aria-disabled")).toBe("true")
    await mount(<TableLoading kind="records" label="加载中" proxy showStatus />)
    expect(Array.from(container.querySelectorAll("th"), (th) => th.textContent))
      .toEqual(["", "主机记录", "类型", "记录值", "TTL", "代理", "状态", "操作"])
    expect(container.querySelectorAll("tbody tr:first-child td")).toHaveLength(8)
  })
})

test("从会话检查到切页加载完成，面包屑始终保留，操作按钮随页面切换", async () => {
  const path = () => container.querySelector('nav[aria-label="页面路径"]')
  const actions = () => container.querySelector(".page-header .page-actions")?.textContent
  let finish!: () => void
  const ready = new Promise<void>((resolve) => { finish = resolve })
  const Next = lazy(async () => {
    await ready
    return { default: () => <PageActions><button>添加 Webhook</button></PageActions> }
  })
  await mount(<PageLayout label="通知通道">正在检查登录状态</PageLayout>)
  const initial = path()
  expect(initial?.textContent).toContain("通知通道")
  await mount(<PageLayout label="通知通道"><PageActions><button>添加通道</button></PageActions></PageLayout>)
  expect(path()).toBe(initial)
  expect(actions()).toBe("添加通道")
  await mount(
    <PageLayout label="Webhook" parent={pages.find((page) => page.hash === "#webhooks")!.parent}>
      <Suspense fallback="正在加载 Webhook"><Next /></Suspense>
    </PageLayout>,
  )
  expect(container.textContent).toContain("正在加载 Webhook")
  expect(path()).toBe(initial)
  expect(initial?.textContent).toContain("Webhook")
  expect(initial?.querySelector('a[href="#messages"]')?.textContent).toBe("推送管理")
  expect(actions()).toBe("")
  await act(async () => finish())
  expect(path()).toBe(initial)
  expect(actions()).toBe("添加 Webhook")
})

test("浏览器标题随页面和自定义站点名称变化", async () => {
  function Title({ page }: { page?: string }) {
    useSiteTitle(page)
    return null
  }
  const original = document.title
  try {
    await mount(<Title />)
    expect(document.title).toBe("Gateway · 控制台")
    await mount(
      <SiteContext.Provider value={{ site: { name: "运维站", logo: "" }, error: "", saved: vi.fn() }}>
        <Title page="DNS 管理" />
      </SiteContext.Provider>,
    )
    expect(document.title).toBe("DNS 管理 · 运维站")
  } finally {
    document.title = original
  }
})

test("通知使用 Kumo 默认样式，标题与说明只出现一次", async () => {
  await mount(<Toasty toastManager={toasts}><div /></Toasty>)
  await act(() => notify("消息已受理", "可在「推送管理 → 消息列表」查看投递结果。"))
  const notices = document.querySelectorAll("[data-toast-title]")
  expect(notices).toHaveLength(1)
  expect(notices[0].textContent).toBe("消息已受理")
  expect(document.querySelector("[data-toast-description]")!.textContent).toBe("可在「推送管理 → 消息列表」查看投递结果。")
  expect(document.querySelector("[data-toast-icon]")).toBeNull()
})

test("网站名称预览和恢复默认仅变更待保存的内容", async () => {
  const site = { name: "测试站", logo: "data:image/png;base64,AA==" }
  await mount(
    <SiteContext.Provider value={{ site, error: "", saved: () => {} }}>
      <Brand />
      <SiteSettings />
    </SiteContext.Provider>,
  )
  const name = container.querySelector<HTMLInputElement>('input:not([type="file"])')!
  const preview = container.querySelector('[aria-label="网站标识预览"]')!
  const save = container.querySelector<HTMLButtonElement>('button[type="submit"]')!
  expect(save.disabled).toBe(true)
  await changeInput(name, "新站")
  expect(preview.textContent).toContain("新站")
  expect(save.disabled).toBe(false)
  const button = (text: string) => Array.from(container.querySelectorAll("button")).find((b) => b.textContent === text)!
  await act(() => button("恢复默认 Logo").click())
  expect(preview.querySelector("img")!.getAttribute("src")).toBe("/gateway.svg")
  expect(name.value).toBe("新站")
  await act(() => button("恢复默认").click())
  expect(name.value).toBe("Gateway")
  expect(container.firstElementChild!.textContent).toBe("测试站")
  expect(container.firstElementChild!.querySelector("img")!.getAttribute("src")).toBe(site.logo)
})

test("密钥输入默认遮挡，显示与隐藏不提交表单也不改变凭据", async () => {
  let submitted = false
  await mount(
    <form onSubmit={(e) => { e.preventDefault(); submitted = true }}>
      <SecretField label="管理令牌" required name="key" />
    </form>,
  )
  const form = container.querySelector("form")!
  const key = form.querySelector<HTMLInputElement>('input[name="key"]')!
  expect(key.validity.valueMissing).toBe(true)
  await changeInput(key, "test-credential")
  expect(key.type).toBe("password")
  await act(() => form.querySelector<HTMLButtonElement>('button[aria-label="显示管理令牌"]')!.click())
  expect(key.type).toBe("text")
  await act(() => form.querySelector<HTMLButtonElement>('button[aria-label="隐藏管理令牌"]')!.click())
  expect(key.type).toBe("password")
  expect(new FormData(form).get("key")).toBe("test-credential")
  expect(submitted).toBe(false)
})

test("同一个通道的两个群组成员可以分别排序和删除", async () => {
  function Rule() {
    const [members, set] = useState<Member[]>([{ id: 3, to: "first" }, { id: 3, to: "second" }])
    return <GroupFields members={members} channels={[channel]} onChange={set} />
  }
  await mount(<Rule />)
  const recipients = () => Array.from(container.querySelectorAll<HTMLInputElement>("input[aria-label$=接收人]"), (i) => i.value)
  const move = container.querySelector<HTMLButtonElement>('button[aria-label="上移 2 · 值班"]')!
  expect(recipients()).toEqual(["first", "second"])
  await act(() => move.click())
  expect(recipients()).toEqual(["second", "first"])
  const remove = container.querySelector<HTMLButtonElement>('button[aria-label="移除 2 · 值班"]')!
  await act(() => remove.click())
  expect(recipients()).toEqual(["second"])
})

test("编辑隐藏的 HTTP 凭据时保留方法、头名称和数字成功值", async () => {
  const http: Channel["config"]["http"] = { method: "PATCH", timeout_seconds: 5, auth: { kind: "bearer" }, headers: [{ name: "X-App" }] }
  const receipt = { path: "result.code", equals: 0, error_path: "/error/id" }
  const editing: Channel = { ...channel, kind: "webhook", config: { ...channel.config, http, receipt } }
  await mount(<form><ChannelFields kind="webhook" editing={editing} /></form>)
  const form = container.querySelector("form")!
  const next = channelValues(form, "webhook", [], true)
  expect(next.config.receipt).toEqual(receipt)
  expect(next.config.http).toEqual({
    ...http,
    auth: { kind: "bearer", token: "" },
    headers: [{ name: "X-App", value: "" }],
  })
  const panel = Array.from(form.querySelectorAll("button")).find((b) => b.textContent === "请求方法、认证和请求头")!
  await act(() => panel.click())
  await changeInput(form.querySelector<HTMLInputElement>('[name="httpBearer"]')!, "new-key")
  await changeInput(form.querySelector<HTMLInputElement>('[name="httpHeaderValue"]')!, "new-value")
  await act(() => panel.click())
  expect(panel.getAttribute("aria-expanded")).toBe("false")
  expect(channelValues(form, "webhook", [], true).config.http).toEqual({
    ...http,
    auth: { kind: "bearer", token: "new-key" },
    headers: [{ name: "X-App", value: "new-value" }],
  })
  await act(() => panel.click())
  const remove = container.querySelector<HTMLButtonElement>('button[aria-label="移除请求头 1"]')!
  await act(() => remove.click())
  expect(channelValues(form, "webhook", [], true).config.http?.headers).toEqual([])
  form.querySelector<HTMLInputElement>('[name="receiptValue"]')!.value = "{}"
  expect(() => channelValues(form, "webhook", [], true)).toThrow("成功值仅支持")
  for (const value of ["9007199254740993", "1e400"]) {
    form.querySelector<HTMLInputElement>('[name="receiptValue"]')!.value = value
    expect(() => channelValues(form, "webhook", [], true)).toThrow("超过可精确表示的数字范围")
  }
})

test("未配置自定义请求与业务回执时保持兼容", async () => {
  await mount(<form><ChannelFields kind="webhook" /></form>)
  const data = channelValues(container.querySelector("form")!, "webhook", [], true)
  expect(data.config.http).toBeNull()
  expect(data.config.receipt).toBeNull()
  expect(data.config.template).toBeNull()
})

test("通道、接收人、结束日期均进入筛选参数，按当地次日零点截止", async () => {
  const filters = { ...emptyFilters, channel: "3", start: "2026-03-07", end: "2026-03-08", recipient: "运维+1" }
  const result = new URLSearchParams()
  await mount(<HistoryFilters filters={filters} channels={[channel]} apply={(v) => appendFilters(result, v)} reset={() => {}} />)
  await act(() => container.querySelector("form")!.requestSubmit())
  expect(result.get("channel_id")).toBe("3")
  expect(result.get("recipient")).toBe("运维+1")
  expect(result.get("from")).toBe(String(new Date(2026, 2, 7).getTime() / 1000))
  expect(result.get("until")).toBe(String(new Date(2026, 2, 9).getTime() / 1000))
})

test("日期筛选保留单侧边界，清除后不再限制时间", () => {
  const day = "2026-12-31"
  const params = (start: string, end: string) => {
    const query = new URLSearchParams()
    appendFilters(query, { ...emptyFilters, start, end })
    return Object.fromEntries(query)
  }
  expect(params("", day)).toEqual({ until: String(new Date(2027, 0, 1).getTime() / 1000) })
  expect(params(day, "")).toEqual({ from: String(new Date(2026, 11, 31).getTime() / 1000) })
  expect(params("", "")).toEqual({})
})

test("推送趋势按各日的起始时间绘制，保留零值和未完成的投递", () => {
  const dates = [
    new Date("2026-03-08T00:00:00-08:00"),
    new Date("2026-03-09T00:00:00-07:00"),
    new Date("2026-03-10T00:00:00-07:00"),
  ]
  const stats = [
    { total: 8, success: 5, failed: 1 },
    { total: 0, success: 0, failed: 0 },
  ]
  const [first, second] = dates.map((d) => d.getTime())
  const series = trendSeries(dates, stats)
  expect(series).toMatchObject([
    { name: "推送总量", data: [[first, 8], [second, 0]] },
    { name: "成功", data: [[first, 5], [second, 0]] },
    { name: "失败", data: [[first, 1], [second, 0]] },
  ])
  expect(trendSeries(dates, stats, "failed")).toEqual([series[2]])
})

test("概览两张卡片共用页头的统计时段，无数据时保留添加监控入口", async () => {
  const paths: string[] = []
  vi.stubGlobal("fetch", async (path: string) => {
    if (path.endsWith("/stream")) return new Response(null, { status: 503 })
    paths.push(path)
    const range = path.split("edges=")[1].split(",").length - 1
    return Response.json(path.includes("/monitors/")
      ? { up: 0, down: 0, paused: 0, maintenance: 0, unknown: 0, days: Array(range).fill([0, 0]) }
      : Array(range).fill({ total: 0, success: 0, failed: 0 }))
  })
  try {
    await mount(
      <PageLayout label="概览" navigation={null}>
        <Overview revision={0} feed={0} refreshButton={null} />
      </PageLayout>,
    )
    expect(Array.from(container.querySelectorAll(".panel-head h2"), (el) => el.textContent))
      .toEqual(["推送趋势", "监控趋势"])
    expect(container.querySelectorAll('.page-actions [aria-label="统计时段"]')).toHaveLength(1)
    const edges = paths[0].split("edges=")[1]
    expect(edges.split(",")).toHaveLength(8)
    expect(paths.sort()).toEqual(["/api/monitors/summary?edges=" + edges, "/api/stats?edges=" + edges])
    expect(container.textContent).toContain("近 7 天暂无推送记录")
    expect(container.querySelector('a[href="#monitors/new"]')?.textContent).toBe("添加监控")
    expect(container.querySelector("figure")).toBeNull()
    const select = container.querySelector<HTMLElement>('.page-actions [aria-label="统计时段"]')!
    await act(() => select.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })))
    const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find((o) => o.textContent === "近 30 天")!
    await act(() => option.click())
    const month = paths[2].split("edges=")[1]
    expect(month.split(",")).toHaveLength(31)
    expect(month.endsWith(edges)).toBe(true)
    expect(paths.slice(2).sort()).toEqual(["/api/monitors/summary?edges=" + month, "/api/stats?edges=" + month])
    expect(container.textContent).toContain("近 30 天暂无推送记录")
  } finally {
    vi.unstubAllGlobals()
  }
})

test("监控曲线保留零可用率和零失败，缺测日期断开", () => {
  const dates = [1, 2, 3, 4].map((d) => new Date(2026, 0, d))
  const stats = [
    { total: 1, success: 0, failed: 1 },
    { total: 0, success: 0, failed: 0 },
    { total: 3, success: 3, failed: 0 },
  ]
  const values = (key: "availability" | "total" | "failed") =>
    trendSeries(dates, stats, key, { monitor: true })[0].data.map((point) => point[1])
  expect(values("availability")).toEqual([0, NaN, 100])
  expect(values("total")).toEqual([1, NaN, 3])
  expect(values("failed")).toEqual([1, NaN, 0])
})

test("趋势图隐藏全零曲线，合并完全相同的总量和成功量，单选仍可分别查看", () => {
  const dates = [new Date(2026, 0, 1), new Date(2026, 0, 2)]
  const zero = { total: 0, success: 0, failed: 0 }
  const stats = [zero, { total: 4, success: 4, failed: 0 }]
  expect(trendSeries(dates, [zero, zero])).toEqual([])
  expect(trendSeries(dates, stats).map((line) => line.name)).toEqual(["推送总量 / 成功"])
  expect(trendSeries(dates, stats, "success").map((line) => line.name)).toEqual(["成功"])
  expect(trendSeries(dates, stats, "failed")).toEqual([])
  expect(trendSeries(dates, [{ total: 1, success: 0, failed: 0 }, stats[1]])).toHaveLength(2)
})

test("发件模板不保留草稿的路由、收件人或排队选项", () => {
  const draft = { content: "test", channels: ["secret"], to: "private", async: true }
  expect(messageFields(draft)).toEqual({ title: "", description: "", url: "", content: "test", render_mode: "raw" })
})

test.each(hookPresets)("$label 的已保存规则能找回示例", (item) => {
  const saved: Hook = {
    id: 1, name: item.label, channel_id: null, enabled: true, created_at: 0,
    fields: item.fields, template: item.template, unavailable_reason: null,
  }
  expect(sampleFor(saved)).toEqual(item.sample)
})

test("批次中尚有待投递项目时不标为成功", async () => {
  await mount(<BatchState counts={{ total: 3, failed: 0, success: 2 }} />)
  expect(container.textContent).toBe("投递中")
  await mount(<BatchState counts={{ total: 3, failed: 1, success: 2 }} />)
  expect(container.textContent).toBe("部分成功")
  await mount(<BatchState counts={{ total: 2, failed: 2, success: 0 }} />)
  expect(container.textContent).toBe("未确认成功")
})

const item: Message = {
  id: 1, channel_id: 3, channel: "值班", kind: "websocket", uuid: "batch", to: "",
  status: "failed", created_at: 1, completed_at: 2, duration_ms: 100, share_url: null,
  error: "设备未连接", failure_kind: "rejected", diagnostic: null,
  retry_uuid: null, retry_of: null, share_expires_at: null, ...messageFields({ content: "hello" }),
}

test("原文和 Markdown 链接继承正文颜色，保留目标和链接属性", async () => {
  const url = "https://example.com/article"
  await mount(<MessageBody message={{ ...item, url }} />)
  const original = container.querySelector("a")!
  expect(original.classList.contains("text-current")).toBe(true)
  expect(original.href).toBe(url)
  expect(original.target).toBe("_blank")
  expect(original.rel).toContain("noreferrer")

  vi.stubGlobal("fetch", async () => Response.json({
    html: `<p><a href="${url}" rel="noreferrer noopener"><strong>查看原文</strong></a></p>`,
  }))
  try {
    await mount(<MessageBody message={{ ...item, render_mode: "markdown", url }} />)
    const markdown = container.querySelector<HTMLAnchorElement>(".markdown a")!
    expect(markdown.classList.contains("text-current")).toBe(true)
    expect(markdown.href).toBe(url)
    expect(markdown.rel).toBe("noreferrer noopener")
    expect(markdown.querySelector("strong")?.textContent).toBe("查看原文")
  } finally {
    vi.unstubAllGlobals()
  }
})

test("最近消息使用带可访问名称的纯图标徽章，完整列表保留状态文字", async () => {
  const success = { ...item, id: 2, status: "success", failure_kind: null, error: null }
  vi.stubGlobal("fetch", async () => Response.json({ total: 2, items: [success, item] }))
  const props = { channels: [channel], filterChannels: [channel], shareHours: null, revision: 0,
    live: true, refresh: vi.fn(), resend: vi.fn() }
  try {
    await mount(<Messages {...props} recent />)
    const badges = () => [...container.querySelectorAll('td [data-kumo-component="Badge"]')]
    expect(badges().map((badge) => badge.textContent)).toEqual(["", ""])
    expect(badges().every((badge) => badge.querySelector("svg"))).toBe(true)
    expect(badges().map((badge) => badge.closest('[role="img"]')?.getAttribute("aria-label")))
      .toEqual(["成功", "明确失败"])
    expect(container.querySelector('a.text-current[href="#messages"]')?.textContent).toBe("查看全部")
    await mount(<Messages {...props} />)
    expect(badges().map((badge) => badge.textContent)).toEqual(["成功", "明确失败"])
  } finally {
    vi.unstubAllGlobals()
  }
})

test("明确失败项可从重试确认返回选择，结果未知项不可选", async () => {
  await mount(
    <BatchDialog
      uuid={item.uuid} refresh={() => {}} open={() => {}} close={() => {}} inspect={() => {}}
      error="" loading={false}
      data={{
        uuid: item.uuid, items: [item, { ...item, id: 2, failure_kind: "unknown" }],
        retryable_ids: [1], removed: 0, removed_failed: 0,
      }}
    />,
  )
  const find = (label: string) => Array.from(document.querySelectorAll("button")).find((b) => b.textContent === label)
  expect(document.querySelector('[aria-label="重试目标 1"]')).toBeTruthy()
  expect(document.querySelector('[aria-label="重试目标 2"]')).toBeNull()
  await act(() => find("重试明确失败项 (1)")!.click())
  expect(find("确认重试")).toBeTruthy()
  await act(() => find("返回选择")!.click())
  expect(find("重试明确失败项 (1)")).toBeTruthy()
})

test("草稿请求未获回执时复用同一幂等键，确认或更改收件人后换新键", () => {
  const pending = new PendingSend()
  const input = { ...messageFields({ content: "hello" }), async: false, channels: ["值班"], to: "first" }
  expect(pending.keyFor(input, false)).toBeUndefined()
  const first = pending.keyFor(input, true)
  expect(first).toMatch(/^[a-f0-9]{32}$/)
  expect(pending.keyFor({ ...input }, true)).toBe(first)
  const next = pending.keyFor({ ...input, to: "second" }, true)
  expect(next).not.toBe(first)
  pending.clear()
  expect(pending.keyFor({ ...input, to: "second" }, true)).not.toBe(next)
  pending.clear()
  expect(pending.keyFor(input, false)).toBeUndefined()
})

test("分享时长清空后不能提交，只有明确填写 0 才长期有效", async () => {
  function Lifetime() {
    const [hours, setHours] = useState("72")
    return <form><ShareLifetime value={hours} change={setHours} description="时长" /></form>
  }
  await mount(<Lifetime />)
  const input = container.querySelector<HTMLInputElement>('[name="share_hours"]')!
  await changeInput(input, "")
  expect(input.value).toBe("")
  expect(input.validity.valueMissing).toBe(true)
  await changeInput(input, "0")
  expect(input.validity.valid).toBe(true)
  expect(new FormData(container.querySelector("form")!).get("share_hours")).toBe("0")
})

test("重新编辑带接收人的消息时显示接收人，停用记录时异步发送不可选", async () => {
  const draft = { ...messageFields({ content: "hello" }), channels: [channel.name], to: "guest" }
  await mount(<Composer draft={draft} channels={[channel]} persist={false} onClose={() => {}} onSent={() => {}} />)
  const form = document.querySelector<HTMLFormElement>("form#send")!
  const trigger = Array.from(form.querySelectorAll("button")).find((b) => b.textContent === "摘要、链接与接收人")!
  expect(trigger.getAttribute("aria-expanded")).toBe("true")
  const recipient = form.querySelector<HTMLInputElement>('input[value="guest"]')!
  expect(recipient.closest("[hidden]")).toBeNull()
  await act(() => trigger.click())
  expect(trigger.getAttribute("aria-expanded")).toBe("false")
  await act(() => trigger.click())
  expect(form.querySelector<HTMLInputElement>('input[value="guest"]')!.value).toBe("guest")
  expect(form.textContent).toContain("未保存记录，仅支持同步外发")
  const queued = form.querySelector('[role="switch"][aria-label="异步发送"]')!
  expect(queued.matches(':disabled, [aria-disabled="true"]')).toBe(true)
  expect(queued.getAttribute("aria-checked")).toBe("false")
})

test("草稿回执丢失后穿插发送模板，原草稿仍复用之前的键", () => {
  const pending = new PendingSend()
  const draft = { ...messageFields({ content: "draft" }), async: false, channels: ["值班"], to: "a" }
  const template = { ...draft, content: "template" }
  const first = pending.keyFor(draft, true)
  const other = pending.keyFor(template, true)
  expect(first).not.toBe(other)
  pending.complete(template)
  expect(pending.keyFor(draft, true)).toBe(first)
  expect(pending.keyFor(template, true)).not.toBe(other)
  pending.clear()
  expect(pending.keyFor(draft, true)).not.toBe(first)
})

test("排队时只能撤销原有分享，领取后可以生成新链接", async () => {
  const shared: Message = { ...item, status: "queued", share_url: "https://gateway.example.org/message/test" }
  await mount(<Sharing item={shared} defaultHours={10} refresh={() => {}} />)
  expect(container.textContent).toContain("撤销分享")
  expect(container.textContent).not.toContain("重新生成链接")
  await mount(<Sharing item={{ ...shared, status: "pending" }} defaultHours={10} refresh={() => {}} />)
  expect(container.textContent).toContain("重新生成链接")
})

test("导出备份时两次输入不同口令会停留在确认表单", async () => {
  await mount(<Backup refresh={() => {}} />)
  const exportButton = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "导出备份")
  await act(() => exportButton!.click())
  const form = document.querySelector<HTMLFormElement>("form#backup")!
  const inputs = form.querySelectorAll<HTMLInputElement>('input[type="password"]')
  expect(inputs).toHaveLength(2)
  await changeInput(inputs[0], "example-for-backup")
  await changeInput(inputs[1], "different-backup")
  await act(() => form.requestSubmit())
  expect(form.textContent).toContain("两次输入的口令不一致")
  expect(form.isConnected).toBe(true)
})

test("添加监控是独立表单，心跳地址仅在创建成功后弹出，确认后返回列表", async () => {
  const before = location.hash
  location.hash = "#monitors/new"
  const refresh = vi.fn()
  const create = vi.fn(async () => Response.json({ id: 1, key: "test-heartbeat" }, { status: 201 }))
  vi.stubGlobal("fetch", create)
  try {
    await mount(
      <PageLayout label="添加监控">
        <NewMonitor channels={[{ ...channel, is_default: true }]} refresh={refresh} />
      </PageLayout>,
    )
    expect([...container.querySelectorAll("#monitor .list-panel .panel-head h2")].map((h) => h.textContent))
      .toEqual(["检测设置", "通知与维护", "公开设置"])
    expect(container.querySelector('.page-actions [form="monitor"]')?.textContent).toBe("创建监控")
    const form = container.querySelector<HTMLFormElement>("form#monitor")!
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    expect(create).not.toHaveBeenCalled()
    await changeInput(form.querySelector<HTMLInputElement>('[name="name"]')!, "备份")
    const kind = form.querySelector<HTMLElement>('[role="combobox"]')!
    await act(() => kind.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })))
    const heartbeat = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find((o) => o.textContent === "心跳监控")!
    await act(() => heartbeat.click())
    await act(() => container.querySelector<HTMLButtonElement>('button[form="monitor"]')!.click())
    expect(create).toHaveBeenCalledWith("/api/monitors", expect.objectContaining({
      method: "POST", body: expect.stringContaining('"kind":"heartbeat"'),
    }))
    expect(refresh).toHaveBeenCalledOnce()
    expect(location.hash).toBe("#monitors/new")
    expect(document.body.textContent).toContain("保存心跳地址")
    const done = [...document.querySelectorAll("button")].find((el) => el.textContent === "已保存")!
    await act(() => done.click())
    expect(location.hash).toBe("#monitors")
  } finally {
    history.replaceState(null, "", location.pathname + before)
    vi.unstubAllGlobals()
  }
})

test("监控默认私有，只有启用公开并填写别名才会提交公开名称", async () => {
  const calls: RequestInit[] = []
  vi.stubGlobal("fetch", async (path: string, options: RequestInit) => {
    expect(path).toBe("/api/monitors")
    calls.push(options)
    return Response.json({ id: 1, key: null }, { status: 201 })
  })
  try {
    for (const publish of [false, true]) {
      const saved = vi.fn()
      await mount(<MonitorForm key={String(publish)} channels={[{ ...channel, is_default: true }]} saved={saved} close={() => {}} />)
      const form = document.querySelector<HTMLFormElement>("form#monitor")!
      const input = (name: string) => form.querySelector<HTMLInputElement>('input[name="' + name + '"]')!
      await changeInput(input("name"), "内部网站")
      await changeInput(input("target"), "https://example.com/health")
      expect(input("public_name")).toBeNull()
      if (publish) {
        const toggles = form.querySelectorAll<HTMLButtonElement>('[role="switch"]')
        await act(() => toggles[toggles.length - 1].click())
        await changeInput(input("public_name"), "主站")
      }
      await act(() => form.requestSubmit())
      expect(saved).toHaveBeenCalledWith(null)
      expect(JSON.parse(String(calls.at(-1)?.body))).not.toHaveProperty("revision")
      expect(JSON.parse(String(calls.at(-1)?.body))).toMatchObject({
        name: "内部网站", public_name: publish ? "主站" : "", target: "https://example.com/health",
        channel_id: null, failures: 3, recoveries: 2, interval: 60, timeout: 10, retry: 20,
      })
    }
  } finally {
    vi.unstubAllGlobals()
  }
})

test("监控编辑期间公开名称被撤下，修改宽限时间仍提交原版本并提示冲突", async () => {
  const fetch = vi.fn(async (_path: string, _options: RequestInit) =>
    Response.json({ message: "监控已更改，请刷新后重试" }, { status: 409 }),
  )
  vi.stubGlobal("fetch", fetch)
  const saved = vi.fn()
  const render = (revision: string, alias: string) => mount(
    <MonitorForm
      monitor={{ id: 2, config: { kind: "heartbeat", name: "任务", public_name: alias, revision } } as Monitor}
      channels={[{ ...channel, is_default: true }]}
      saved={saved}
      close={() => {}}
    />,
  )
  try {
    await render("before", "备份")
    const form = document.querySelector<HTMLFormElement>("form#monitor")!
    await changeInput(form.querySelector<HTMLInputElement>('[name="grace"]')!, "120")
    await render("after", "")
    await act(() => form.requestSubmit())
    expect(fetch).toHaveBeenCalledWith("/api/monitors/2", expect.objectContaining({ method: "PUT" }))
    expect(JSON.parse(String(fetch.mock.calls[0][1].body))).toMatchObject({
      revision: "before", grace: 120, public_name: "备份",
    })
    expect(form.textContent).toContain("监控已更改，请刷新后重试")
    expect(saved).not.toHaveBeenCalled()
  } finally {
    vi.unstubAllGlobals()
  }
})
