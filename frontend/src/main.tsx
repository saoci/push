import { lazy, Suspense, useCallback, useEffect, useState } from "react"
import { createRoot } from "react-dom/client"
import { PanelLoading, SessionLoading } from "./components/Loading"
import { Button, Input, LayerCard, KumoLocaleProvider, useSidebar } from "@cloudflare/kumo"
import { ArrowClockwise, PaperPlaneTilt, X } from "@phosphor-icons/react"
import { Navigation, NavigationProvider, NavigationToggle, pages } from "./components/Navigation"
import { api, reason, useRemote, type Channel, type Draft, type Report, type Session } from "./api"
import { Alert, Brand } from "./components/Common"
import { Composer } from "./components/Composer"
import { Trend } from "./components/Trend"
import { useLive } from "./hooks/useLive"
import { Messages } from "./pages/Messages"
import "./styles.css"

const Channels = lazy(() => import("./pages/Channels"))
const Settings = lazy(() => import("./pages/Settings"))
const Webhooks = lazy(() => import("./pages/Webhooks"))
const Guide = lazy(() => import("./pages/Guide"))
const current = () =>
  Math.max(
    0,
    pages.findIndex((p) => p.hash === location.hash),
  )

function Console({ session, logout }: { session: Session; logout: () => void }) {
  const { isMobile, openMobile } = useSidebar()
  const [page, navigate] = useState(current)
  const [revision, update] = useState(0)
  const refresh = useCallback(() => update((n) => n + 1), [])
  const [feed, updateFeed] = useState(0)
  const live = useLive(useCallback(() => updateFeed((n) => n + 1), []))
  const recordsVersion = feed + revision
  const { data: channels = [], error, loading } = useRemote<Channel[]>("channels", revision)
  const [draft, compose] = useState<Draft | null>(null)
  const [report, show] = useState<Report | null>(null)
  const [logoutError, setLogoutError] = useState("")
  const [exiting, setExiting] = useState(false)
  const selected = channels.find((c) => c.is_default)
  const failures = report?.results.filter((r) => r.status === "failed") ?? []

  useEffect(() => {
    function onHash() {
      navigate(current())
      show(null)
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
  function start(ch?: Channel, m?: Report["results"][number]) {
    show(null)
    compose({
      channels: ch ? [ch.name] : [],
      title: m?.title ?? "",
      content: m?.content ?? "",
      description: m?.description ?? "",
      to: m?.to ?? "",
      url: m?.url ?? "",
      render_mode: m?.render_mode ?? "raw",
    })
  }
  const historyProps = {
    channels,
    revision: recordsVersion,
    live,
    refresh,
    resend: (m: Report["results"][number], ch: Channel) => start(ch, m),
  }
  return (
    <>
      <Navigation
        page={page}
        connected={channels.length > 0}
        error={error}
        version={session.version}
        exiting={exiting}
        signout={signout}
      />
      <main className="workspace" inert={isMobile && openMobile}>
        <header>
          <NavigationToggle />
          <h1>{pages[page].title}</h1>
          <Button
            title="刷新"
            shape="square"
            aria-label="刷新"
            icon={ArrowClockwise}
            loading={loading}
            onClick={refresh}
          />
          <Button
            variant="primary"
            icon={PaperPlaneTilt}
            disabled={!selected}
            onClick={() => start(selected)}
          >
            发送消息
          </Button>
        </header>
        <Alert text={error || logoutError} />
        {report && (
          <div role="status" className={"notice " + (report.success ? "positive" : "negative")}>
            <div>
              {report.results.some((m) => m.status === "queued")
                ? "已加入队列，可在消息记录中查看投递结果"
                : report.success
                  ? "已成功发送到 " + report.results.length + " 个通道"
                  : "成功 " +
                    (report.results.length - failures.length) +
                    " 个，失败 " +
                    failures.length +
                    " 个"}
              {failures.map((msg) => (
                <p key={msg.id}>
                  {msg.channel} · {msg.error}
                </p>
              ))}
            </div>
            <Button
              variant="ghost"
              shape="square"
              aria-label="关闭通知"
              icon={X}
              onClick={() => show(null)}
            />
          </div>
        )}
        {page === 0 && (
          <>
            <Trend revision={recordsVersion} />
            <Messages
              {...historyProps}
              more={() => {
                location.hash = "#messages"
              }}
            />
          </>
        )}
        <Suspense fallback={<PanelLoading label={"正在加载" + pages[page].title} />}>
          {page === 1 &&
            (loading && !channels.length ? (
              <PanelLoading label="正在加载通道" />
            ) : (
              <Channels channels={channels} onChange={refresh} send={start} onReport={show} />
            ))}
          {page === 2 && <Messages {...historyProps} />}
          {page === 3 && <Webhooks channels={channels} revision={revision} refresh={refresh} />}
          {page === 4 && <Guide />}
          {page === 5 && <Settings revision={revision} refresh={refresh} />}
        </Suspense>
      </main>
      <Composer
        draft={draft}
        channels={channels}
        onClose={() => compose(null)}
        onSent={(r) => {
          show(r)
          refresh()
          window.scrollTo(0, 0)
        }}
      />
    </>
  )
}

function App() {
  const [session, setSession] = useState<Session | null>()
  const [error, setError] = useState("")
  const [pending, setPending] = useState(false)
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
  async function login(form: HTMLFormElement) {
    const key = String(new FormData(form).get("key")).trim()
    if (!key) return setError("请输入管理令牌")
    setPending(true)
    setError("")
    try {
      setSession(await api<Session>("session", "POST", undefined, key))
    } catch (e) {
      setError(reason(e))
    } finally {
      setPending(false)
    }
  }
  if (session === undefined) return <SessionLoading />
  if (session)
    return (
      <NavigationProvider>
        <Console
          session={session}
          logout={() => {
            setSession(null)
            setError("")
          }}
        />
      </NavigationProvider>
    )
  return (
    <main className="login">
      <LayerCard className="login-panel">
        <Brand />
        <div>
          <h1>登录控制台</h1>
          <p className="muted">
            使用首次启动日志中的 <code>ADMIN_TOKEN</code> 登录。
          </p>
        </div>
        <form
          className="fields"
          onSubmit={(event) => {
            event.preventDefault()
            void login(event.currentTarget)
          }}
        >
          <input hidden readOnly value="admin" autoComplete="username" />
          <Input
            name="key"
            label="管理令牌"
            required
            type="password"
            autoComplete="current-password"
            placeholder="输入管理令牌"
          />
          <Alert text={error} />
          <Button type="submit" variant="primary" loading={pending}>
            登录
          </Button>
        </form>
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
    <App />
  </KumoLocaleProvider>,
)
