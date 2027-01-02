import { useState } from "react"
import { Badge, Button, ClipboardText, LayerCard, Link, LayerDialog as Dialog, Tooltip } from "@cloudflare/kumo"
import { ArrowLeft, ArrowSquareOut, Globe, PencilSimple, Plus, Trash } from "@phosphor-icons/react"
import { api, reason, useRemote } from "../api"
import type { Monitor } from "../monitors"
import { statusPath, type PageSummary, type StatusPage } from "../statusPages"
import { Alert, notify } from "./Common"
import { PanelLoading } from "./Loading"
import { StatusPageForm } from "./StatusPageForm"
import "../status-page-admin.css"

interface Props {
  monitors: Monitor[]
  revision: number
  feed?: number
  refresh: () => void
  close: () => void
}

type Action = { page: PageSummary; kind: "delete" | "publish" | "unpublish" }
const verbs = { delete: "删除", publish: "发布", unpublish: "下线" }

// Older responses carried only the default public name.
function memberships(m: Monitor) {
  return m.status_pages ?? (m.config.public_name
    ? [{ slug: "", name: m.config.public_name, title: "默认页", published: true }] : [])
}

export function StatusPageIndicator({ monitor }: { monitor: Monitor }) {
  const pages = memberships(monitor)
  if (!pages.length) return null
  const published = pages.filter((p) => p.published)
  const label = published.length ? "已公开 · " + published.map((p) => p.title).join("、") : "仅在草稿中"
  return (
    <Tooltip content={label} render={<span className="status-page-indicator" />}>
      {published.length ? <Globe size={15} aria-label={label} /> : <PencilSimple size={15} aria-label={label} />}
    </Tooltip>
  )
}

export function StatusPageLinks({ monitor }: { monitor: Monitor }) {
  const pages = memberships(monitor)
  return (
    <div>
      <dt>状态页</dt>
      <dd>
        {!pages.length && "未公开"}
        {pages.map((p) => (
          <div key={p.slug}>
            {p.published ? (
              <Link variant="plain" href={statusPath(p.slug)} target="_blank" rel="noopener noreferrer">
                {p.title} · {p.name} <ArrowSquareOut size={13} aria-hidden />
              </Link>
            ) : <span className="muted">{p.title} · {p.name}（草稿）</span>}
          </div>
        ))}
      </dd>
    </div>
  )
}

export function StatusPages({ monitors, revision, feed, refresh, close }: Props) {
  const { data, error, loading } = useRemote<PageSummary[]>("status-pages", revision, feed)
  const [editor, edit] = useState<StatusPage | "new">()
  const [action, ask] = useState<Action>()
  const [problem, report] = useState("")
  const [busy, setBusy] = useState<number>()

  async function open(page: PageSummary) {
    if (busy) return
    setBusy(page.id)
    report("")
    try {
      edit(await api<StatusPage>("status-pages/" + page.id))
    } catch (e) {
      report(reason(e))
    } finally {
      setBusy(undefined)
    }
  }

  function confirm(next?: Action) {
    report("")
    ask(next)
  }

  async function apply() {
    if (busy || !action) return
    const { page, kind } = action
    const path = "status-pages/" + page.id
    setBusy(page.id)
    report("")
    try {
      if (kind === "delete") {
        await api(path + "?revision=" + page.revision, "DELETE")
      } else {
        // Publishing from the list must refer to the exact draft the admin saw.
        const { id, ...config } = await api<StatusPage>(path)
        if (id !== page.id || config.revision !== page.revision)
          throw new Error("状态页已变更，请取消后核对最新内容。")
        await api(path, "PUT", { ...config, published: kind === "publish" })
      }
      notify("状态页已" + verbs[kind])
      ask(undefined)
    } catch (e) {
      report(reason(e))
    } finally {
      refresh()
      setBusy(undefined)
    }
  }

  return (
    <>
      <div><Button icon={ArrowLeft} variant="ghost" disabled={!!busy} onClick={close}>返回监控列表</Button></div>
      <Alert text={error || (!action ? problem : "")} />
      {loading && !data ? <PanelLoading label="正在加载状态页" /> : (
        <LayerCard>
          <LayerCard.Secondary className="panel-head wrap-items">
            <h2>状态页管理</h2>
            <Button variant="primary" icon={Plus} disabled={!!busy} onClick={() => { report(""); edit("new") }}>
              新建状态页
            </Button>
          </LayerCard.Secondary>
          <LayerCard.Primary className="flush">
            {data?.map((page) => {
              const path = statusPath(page.slug)
              const primary = page.id === 1
              return (
                <div className="channel-row status-page-row" key={page.id}>
                  <div className="fields">
                    <div className="inline-item wrap-items">
                      <strong>{page.title}</strong>
                      <Badge variant={primary ? "info" : page.published ? "success" : "secondary"}>
                        {primary ? "默认页" : page.published ? "已发布" : "草稿"}
                      </Badge>
                      <span className="muted">{page.service_count} 项服务 · {page.announcement_count} 条公告</span>
                    </div>
                    <div className="inline-item wrap-items">
                      {page.published ? (
                        <>
                          <ClipboardText
                            size="sm"
                            text={path}
                            textToCopy={location.origin + path}
                            labels={{ copyAction: "复制 " + page.title + " 的链接" }}
                            tooltip={{ text: "复制链接", copiedText: "已复制链接" }}
                          />
                          <Link variant="plain" className="inline-item" href={path} target="_blank" rel="noopener noreferrer">
                            查看 <ArrowSquareOut size={15} />
                          </Link>
                        </>
                      ) : <code className="muted">{path}</code>}
                    </div>
                  </div>
                  <div className="actions">
                    <Button icon={PencilSimple} disabled={!!busy} loading={!action && busy === page.id} onClick={() => void open(page)}>
                      编辑
                    </Button>
                    {!primary && (
                      <>
                        <Button
                          disabled={!!busy}
                          onClick={() => confirm({ page, kind: page.published ? "unpublish" : "publish" })}
                        >
                          {page.published ? "下线" : "发布"}
                        </Button>
                        <Button
                          variant="ghost"
                          shape="square"
                          icon={Trash}
                          disabled={!!busy}
                          aria-label={"删除 " + page.title}
                          title="删除状态页"
                          onClick={() => confirm({ page, kind: "delete" })}
                        />
                      </>
                    )}
                  </div>
                </div>
              )
            })}
          </LayerCard.Primary>
        </LayerCard>
      )}
      <p className="muted">每页独立选择服务和公告。任何人都可以免登录访问已发布的链接，页面之间不会互相列出。</p>
      {editor && (
        <StatusPageForm
          page={editor === "new" ? undefined : editor}
          monitors={monitors}
          close={() => edit(undefined)}
          saved={(result) => {
            notify(result.published ? "已保存并公开状态页" : "已保存状态页草稿")
            edit(undefined)
            refresh()
          }}
        />
      )}
      {action && (
        <Dialog.Alert open onOpenChange={(v) => !v && confirm()} dismissDisabled={!!busy}>
          <Dialog.Content size="sm" closeLabel="关闭">
            <Dialog.Title>{verbs[action.kind]}状态页</Dialog.Title>
            <Dialog.Body>
              <p className="problem">
                「{action.page.title}」{statusPath(action.page.slug)}
                {action.kind === "delete"
                  ? " 和本页公告将永久删除，监控任务及其他页面不受影响。"
                  : action.kind === "publish"
                    ? " 即将公开。任何人都可查看所选服务和展示中的公告。"
                    : " 将停止公开访问，配置会保留为草稿。"}
              </p>
              <Alert text={problem} />
            </Dialog.Body>
            <Dialog.Actions dismissLabel="取消">
              <Dialog.Action
                variant={action.kind === "publish" ? "primary" : "destructive"}
                loading={!!busy}
                onClick={() => void apply()}
              >
                确认{verbs[action.kind]}
              </Dialog.Action>
            </Dialog.Actions>
          </Dialog.Content>
        </Dialog.Alert>
      )}
    </>
  )
}
