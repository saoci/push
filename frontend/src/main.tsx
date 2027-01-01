import { lazy, Suspense, useEffect, useState } from "react"
import { createRoot } from "react-dom/client"
import { PanelLoading, SessionLoading } from "./components/Loading"
import { Button, Input, LayerCard, KumoLocaleProvider } from "@cloudflare/kumo"
import {
  ArrowClockwise,
  Code,
  House,
  Notepad,
  PaperPlaneTilt,
  SignOut,
  Stack,
  X,
} from "@phosphor-icons/react"
import { api, reason, useRemote, type Channel, type Draft, type Report, type Session } from "./api"
import { Alert, Brand } from "./components/Common"
import { Composer } from "./components/Composer"
import { Trend } from "./components/Trend"
import { Channels } from "./pages/Channels"
import { Messages } from "./pages/Messages"
import "./styles.css"

const Guide = lazy(() => import("./pages/Guide"))
const pages = [
  { title: "概览", icon: House, hash: "#overview" },
  { title: "推送通道", icon: Stack, hash: "#channels" },
  { title: "消息记录", icon: Notepad, hash: "#messages" },
  { title: "API 接入", icon: Code, hash: "#api" },
]
const current = () =>
  Math.max(
    0,
    pages.findIndex((p) => p.hash === location.hash),
  )

function Console({ session, logout }: { session: Session; logout: () => void }) {
  const [page, navigate] = useState(current)
  const [revision, update] = useState(0)
  const refresh = () => update((n) => n + 1)
  const { data: channels = [], error, loading } = useRemote<Channel[]>("channels", revision)
  const [draft, compose] = useState<Draft | null>(null)
  const [report, show] = useState<Report | null>(null)
  const [logoutError, setLogoutError] = useState("")
  const [exiting, setExiting] = useState(false)
  const selected = channels.find((c) => c.is_default)
  const failures = report?.results.filter((r) => r.status !== "success") ?? []

  useEffect(() => {
    function onHash() {
      navigate(current())
      show(null)
      window.scrollTo(0, 0)
    }
    function visible() {
      if (!document.hidden) refresh()
    }
    const timer = setInterval(visible, 30000)
    window.addEventListener("hashchange", onHash)
    document.addEventListener("visibilitychange", visible)
    return () => {
      clearInterval(timer)
      window.removeEventListener("hashchange", onHash)
      document.removeEventListener("visibilitychange", visible)
    }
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
  function start(ch?: Channel, title = "", content = "") {
    show(null)
    compose({ channels: ch ? [ch.name] : [], title, content })
  }
  const historyProps = {
    channels,
    revision,
    resend: (m: Report["results"][number], c: Channel) => start(c, m.title, m.content),
  }
  return (
    <>
      <aside className="sidebar">
        <Brand />
        <nav aria-label="主菜单">
          {pages.map(({ title, icon, hash }, i) => (
            <Button
              key={hash}
              variant="ghost"
              aria-current={page === i ? "page" : undefined}
              icon={icon}
              onClick={() => {
                location.hash = hash
              }}
            >
              {title}
            </Button>
          ))}
        </nav>
        <footer>
          <span className="inline-item">
            <span className={error ? "dot failed" : channels.length ? "dot success" : "dot"} />
            {error ? "连接异常" : channels.length ? "服务正常" : "连接中"}
          </span>
          <span className="version">v{session.version}</span>
          <Button
            title="退出登录"
            shape="square"
            aria-label="退出登录"
            icon={SignOut}
            loading={exiting}
            onClick={signout}
          />
        </footer>
      </aside>
      <main className="workspace">
        <header>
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
              {report.success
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
            <Trend revision={revision} />
            <Messages
              {...historyProps}
              more={() => {
                location.hash = "#messages"
              }}
            />
          </>
        )}
        {page === 1 &&
          (loading && !channels.length ? (
            <PanelLoading label="正在加载通道" />
          ) : (
            <Channels channels={channels} onChange={refresh} send={(ch) => start(ch)} />
          ))}
        {page === 2 && <Messages {...historyProps} />}
        {page === 3 && (
          <Suspense fallback={<PanelLoading label="正在加载 API 示例" />}>
            <Guide />
          </Suspense>
        )}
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
      <Console
        session={session}
        logout={() => {
          setSession(null)
          setError("")
        }}
      />
    )
  return (
    <main className="login">
      <LayerCard className="login-panel">
        <Brand />
        <div>
          <h1>登录控制台</h1>
          <p className="muted">
            使用部署时设置的 <code>ADMIN_TOKEN</code> 登录。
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
