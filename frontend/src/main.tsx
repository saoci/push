import { lazy, Suspense, useCallback, useEffect, useState } from "react"
import { createRoot } from "react-dom/client"
import { SessionLoading } from "./components/Loading"
import { MessagesLoading, PageLoading } from "./components/PageLoading"
import { PublicStatusLoading } from "./components/PublicStatusLoading"
import { Banner, Button, LayerCard, Link, KumoLocaleProvider, RefreshButton, Toasty, useSidebar } from "@cloudflare/kumo"
import { GithubLogo, X } from "@phosphor-icons/react"
import { Navigation, NavigationLoading, NavigationProvider, NavigationToggle, pages } from "./components/Navigation"
import {
  api,
  needsInbox,
  reason,
  startGithub,
  useRemote,
  type Channel,
  type Draft,
  type LoginMethods,
  type Report,
  type Session,
  type Settings as Preferences,
} from "./api"
import { SecretField } from "./components/Secrets"
import { Alert, notify, statusLabels, toasts } from "./components/Common"
import { PageLayout } from "./components/PageHeader"
import { MessageActions } from "./components/PageControls"
import { Brand, SiteProvider, useSiteTitle } from "./components/Brand"
import { ThemePicker } from "./components/ThemePicker"
import Overview from "./pages/Overview"
import { useLive } from "./hooks/useLive"
import "./styles.css"

const Composer = lazy(() => import("./components/Composer").then(({ Composer }) => ({ default: Composer })))
const Monitors = lazy(() => import("./pages/Monitors"))
const NewMonitor = lazy(() => import("./pages/NewMonitor"))
const StatusPageManagement = lazy(() => import("./pages/StatusPageManagement"))
const Dns = lazy(() => import("./pages/Dns"))
const PublicStatus = lazy(() => import("./pages/PublicStatus"))
const Messages = lazy(() => import("./pages/Messages"))
const Channels = lazy(() => import("./pages/Channels"))
const Settings = lazy(() => import("./pages/Settings"))
const Webhooks = lazy(() => import("./pages/Webhooks"))
const Guide = lazy(() => import("./pages/Guide"))
const githubMessages = new Map([
  ["cancelled", "已取消 GitHub 授权。"],
  ["expired", "GitHub 授权已过期或无效，请在同一浏览器重新操作。"],
  ["denied", "该 GitHub 账号没有管理权限，请切换到已绑定的账号。"],
  ["failed", "GitHub 授权失败，请检查网络、应用凭据和回调地址后重试。"],
])
const url = new URL(location.href)
const githubError = githubMessages.get(url.searchParams.get("github") ?? "") ?? ""
if (githubError) {
  url.searchParams.delete("github")
  history.replaceState(null, "", url)
}

const current = () =>
  Math.max(
    0,
    pages.findIndex((p) => p.hash === location.hash),
  )

// Keep page content out of the sidebar's per-pixel resize updates.
function Workspace({ section, children }: { section: string; children: React.ReactNode }) {
  const { isMobile, openMobile } = useSidebar()
  return (
    <main className="workspace" data-page={section.slice(1)} inert={isMobile && openMobile}>
      {children}
    </main>
  )
}

function Console({
  session,
  logout,
  authError,
}: {
  session: Session | undefined
  logout: () => void
  authError: string
}) {
  const [page, navigate] = useState(current)
  const { hash: section, title, parent } = pages[page]
  useSiteTitle(section === "#overview" ? undefined : title)
  const [logoutError, setLogoutError] = useState("")
  const [exiting, setExiting] = useState(false)

  useEffect(() => {
    function onHash() {
      navigate(current())
      window.scrollTo(0, 0)
    }
    window.addEventListener("hashchange", onHash)
    return () => window.removeEventListener("hashchange", onHash)
  }, [])

  async function signout() {
    setExiting(true)
    try {
      await api("session", "DELETE")
      logout()
    } catch (e) {
      setLogoutError(reason(e))
    } finally {
      setExiting(false)
    }
  }

  return (
    <>
      {session ? (
        <Navigation section={section} version={session.version} exiting={exiting} signout={signout} />
      ) : <NavigationLoading section={section} />}
      <Workspace section={section}>
        <PageLayout label={title} parent={parent} navigation={<NavigationToggle disabled={!session} />}>
          {session ? (
            <ConsoleContent section={section} title={title} authError={authError} logoutError={logoutError} />
          ) : <PageLoading section={section} label="正在检查登录状态" />}
        </PageLayout>
      </Workspace>
    </>
  )
}

function ConsoleContent({ section, title, authError, logoutError }: {
  section: string
  title: string
  authError: string
  logoutError: string
}) {
  const [revision, update] = useState(0)
  const refresh = useCallback(() => update((n) => n + 1), [])
  const [feed, updateFeed] = useState(0)
  const live = useLive(useCallback(() => updateFeed((n) => n + 1), []))
  const recordsVersion = feed + revision
  const { data: channelData, error, loading } = useRemote<Channel[]>("channels", revision)
  const channels = channelData ?? []
  const preferences = useRemote<Preferences>("settings", revision)
  const persist = preferences.data?.persist ?? true
  const usable = persist ? channels : channels.filter((c) => !needsInbox(c, channels))
  // Defer loading until first use; null keeps the dialog mounted while it closes.
  const [draft, compose] = useState<Draft | null>()
  const [report, setReport] = useState<Report | null>(null)
  const selected = usable.find((c) => c.is_default)
  const unconfirmed = report?.results.filter((r) => r.status !== "success") ?? []

  function show(result: Report | null, fromTemplate = false) {
    if (!result || !result.success) {
      setReport(result)
      return
    }
    setReport(null)
    const queued = result.results.some((r) => r.status === "queued" || r.status === "pending")
    const detail = result.replayed ? "已找到原批次，未重复发送。" : queued ? "可在「推送管理 → 消息列表」查看投递结果。" : ""
    notify(
      queued ? "消息已受理" : "已成功发送到 " + result.results.length + " 个目标",
      fromTemplate ? detail + "原草稿已保留。" : detail || undefined,
    )
  }

  useEffect(() => {
    setReport(null)
  }, [section])

  function start(ch?: Channel, m?: Report["results"][number]) {
    show(null)
    compose({
      channels: ch ? [ch.name] : [],
      title: m?.title ?? "",
      content: m && m.content !== m.description ? m.content : "",
      description: m?.description ?? "",
      to: m?.to ?? "",
      url: m?.url ?? "",
      render_mode: m?.render_mode ?? "raw",
    })
  }
  const historyProps = {
    channels: usable,
    filterChannels: channels,
    shareHours: preferences.data?.share ? preferences.data.share_hours : null,
    revision: recordsVersion,
    live,
    refresh,
    resend: (m: Report["results"][number], ch: Channel) => start(ch, m),
  }
  const refreshButton = <RefreshButton title="刷新" aria-label="刷新" loading={loading} onClick={refresh} />
  return (
    <>
      {section === "#messages" && (
        <MessageActions refreshButton={refreshButton} send={selected ? () => start(selected) : undefined} />
      )}
      <Alert text={error || logoutError || (section === "#settings" ? authError : preferences.error)} />
      {(section === "#messages" || section === "#channels") && !persist && !selected && channels.length > 0 && (
        <Alert text="当前默认通道需要本地收件箱，请修改默认通道或开启消息记录。" />
      )}
      {report && (
        <Banner
          role="alert"
          variant="error"
          title={"成功 " + (report.results.length - unconfirmed.length) + " 个，未确认成功 " + unconfirmed.length + " 个"}
          description={
            <div className="problem">
              {report.replayed && "已找到原批次，未重复发送。"}
              {unconfirmed.map((msg, index) => (
                <p key={msg.id || index}>
                  {msg.channel}{msg.to && " · " + msg.to} · {statusLabels[msg.failure_kind ?? msg.status]}
                  {msg.error && " · " + msg.error}
                </p>
              ))}
            </div>
          }
          action={<Button variant="ghost" shape="square" aria-label="关闭通知" icon={X} onClick={() => show(null)} />}
        />
      )}
      {section === "#overview" && (
        <Overview revision={revision} feed={feed} refreshButton={refreshButton} />
      )}
      <Suspense key={section} fallback={
        section === "#overview" || section === "#messages"
          ? <MessagesLoading recent={section === "#overview"} />
          : <PageLoading section={section} label={"正在加载" + title} />
      }>
        {section === "#overview" && <Messages {...historyProps} recent />}
        {section === "#monitors" && (
          <Monitors channels={usable} revision={revision} messageFeed={feed} refresh={refresh} />
        )}
        {section === "#monitors/new" && (
          loading && !channelData ? <PageLoading section={section} label="正在加载通知通道" /> : (
            <NewMonitor channels={usable} refresh={refresh} />
          )
        )}
        {section === "#monitors/status-pages" && <StatusPageManagement revision={revision} refresh={refresh} />}
        {(section === "#dns" || section === "#dns/accounts" || section === "#dns/changes") && (
          <Dns section={section} channels={usable} revision={revision} />
        )}
        {section === "#channels" &&
          (loading && !channelData ? (
            <PageLoading section={section} label="正在加载通道" />
          ) : (
            <Channels
              revision={recordsVersion}
              channels={channels}
              persist={persist}
              onChange={refresh}
              send={start}
              onReport={show}
            />
          ))}
        {section === "#messages" && <Messages {...historyProps} />}
        {section === "#webhooks" && <Webhooks channels={channels} persist={persist} revision={revision} refresh={refresh} />}
        {section === "#api" && <Guide />}
        {section === "#settings" && (
          <Settings
            channels={channels}
            revision={revision}
            refresh={refresh}
            preferences={preferences}
            needsHistory={channels.some((c) => c.is_default && needsInbox(c, channels))}
          />
        )}
      </Suspense>
      {draft !== undefined && (
        <Suspense fallback={null}>
          <Composer
            draft={draft}
            channels={usable}
            persist={persist}
            onClose={() => compose(null)}
            onSent={(r, fromTemplate) => {
              show(r, fromTemplate)
              refresh()
              window.scrollTo(0, 0)
            }}
          />
        </Suspense>
      )}
    </>
  )
}

function App() {
  const [session, setSession] = useState<Session | null>()
  const [error, setError] = useState(githubError)
  useEffect(() => {
    void api<Session | undefined>("session")
      .then((value) => setSession(value ?? null))
      .catch((e) => {
        setError(reason(e))
        setSession(null)
      })
    function expired() {
      setSession(null)
      setError("会话已过期，请重新登录")
    }
    window.addEventListener("session-ended", expired)
    return () => window.removeEventListener("session-ended", expired)
  }, [])
  if (session === null) return <Login error={error} setError={setError} setSession={setSession} />
  return (
    <NavigationProvider>
      <Console
        session={session}
        authError={error}
        logout={() => {
          setSession(null)
          setError("")
        }}
      />
    </NavigationProvider>
  )
}

function Login({
  error,
  setError,
  setSession,
}: {
  error: string
  setError: (message: string) => void
  setSession: (session: Session) => void
}) {
  useSiteTitle()
  const { data, loading, error: loadError } = useRemote<LoginMethods>("auth/github", 0)
  const [pending, setPending] = useState<"token" | "github">()
  async function login(form?: HTMLFormElement) {
    setError("")
    setPending(form ? "token" : "github")
    try {
      if (!form) return await startGithub()
      const key = String(new FormData(form).get("key")).trim()
      if (!key) return setError("请输入管理令牌")
      setSession(await api<Session>("session", "POST", undefined, { token: key }))
    } catch (e) {
      setError(reason(e))
    } finally {
      setPending(undefined)
    }
  }
  if (loading) return <SessionLoading />
  return (
    <main className="login">
      <div className="login-tools"><ThemePicker /></div>
      <LayerCard className="login-panel">
        <Brand />
        <div>
          <h1>登录控制台</h1>
          {data && !data.github && (
            <p className="muted">
              使用服务端数据目录中 <code>admin.token</code> 文件里的管理令牌登录。
            </p>
          )}
          {data && !data.token_login && <p className="muted">请使用已绑定的 GitHub 账号登录。</p>}
        </div>
        <form
          className="fields"
          onSubmit={(event) => {
            event.preventDefault()
            void login(event.currentTarget)
          }}
        >
          {data?.token_login && (
            <>
              <input hidden readOnly value="admin" autoComplete="username" />
              <SecretField
                name="key"
                label="管理令牌"
                required
                autoComplete="current-password"
                placeholder="输入管理令牌"
              />
            </>
          )}
          <Alert text={error || loadError} />
          {loadError && (
            <Button type="button" onClick={() => location.reload()}>
              重新加载
            </Button>
          )}
          {data?.token_login && (
            <Button
              type="submit"
              variant="primary"
              disabled={!!pending}
              loading={pending === "token"}
            >
              登录
            </Button>
          )}
          {data?.github && data.token_login && <div className="login-divider">或</div>}
          {data?.github && (
            <Button
              type="button"
              variant={data.token_login ? "secondary" : "primary"}
              className="github-login"
              disabled={!!pending}
              loading={pending === "github"}
              onClick={() => void login()}
            >
              <GithubLogo weight="fill" size={18} aria-hidden />
              使用 GitHub 登录
            </Button>
          )}
        </form>
        <Link href="/status" variant="current">查看服务状态</Link>
      </LayerCard>
    </main>
  )
}
createRoot(document.getElementById("root")!).render(
  <KumoLocaleProvider
    translations={{
      label: { optional: "（选填）", tooltip: "说明" },
      layerDialog: { cancel: "取消", close: "关闭" },
    }}
  >
    <Toasty toastManager={toasts}>
      <SiteProvider>
        {/^\/status(?:\/|$)/.test(location.pathname) ? (
          <Suspense fallback={<PublicStatusLoading />}><PublicStatus /></Suspense>
        ) : <App />}
      </SiteProvider>
    </Toasty>
  </KumoLocaleProvider>,
)
