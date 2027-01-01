import { useState } from "react"
import { Button, Input, Select, Textarea } from "@cloudflare/kumo"
import { PencilSimple, Plus, Trash } from "@phosphor-icons/react"
import { api, reason, useRemote, type Content, type Draft, type Format, type Report } from "../api"
import { Alert } from "./Common"
import { MessageBody } from "./MessageBody"
import { PanelLoading } from "./Loading"

export const formats = { raw: "纯文本", markdown: "Markdown", code: "代码" }
export type TemplateBody = Omit<Content, "to">
type Entry = { id: number; name: string; template: Partial<TemplateBody>; variables: string[] }
type Edit = { id?: number; name: string; template: TemplateBody }

interface Props {
  draft: Draft
  queued: boolean
  busy: boolean
  lock: (pending: boolean) => void
  apply: (body: TemplateBody) => void
  send: (body: TemplateBody) => Promise<Report>
}

// Route selection, recipients and queue mode always come from the live composer.
export function messageFields(content: Partial<TemplateBody>): TemplateBody {
  return {
    title: content.title ?? "",
    description: content.description ?? "",
    content: content.content ?? "",
    url: content.url ?? "",
    render_mode: content.render_mode ?? "raw",
  }
}

export function MessageTemplates({ draft, queued, busy, lock, apply, send }: Props) {
  const [revision, refresh] = useState(0)
  const { data = [], loading, error } = useRemote<Entry[]>("templates", revision)
  const [selected, select] = useState<number>()
  const current = data.find((item) => item.id === selected) ?? data[0]
  const [editor, edit] = useState<Edit>()
  const [removing, confirm] = useState(false)
  const [values, change] = useState(new Map<string, string>())
  const [preview, display] = useState<Content>()
  const [problem, warn] = useState("")
  const [notice, notify] = useState("")

  function reset() {
    warn("")
    notify("")
    display(undefined)
    confirm(false)
  }
  function choose(id?: number) {
    reset()
    select(id)
    change(new Map())
    edit(undefined)
  }
  function start(item?: Entry) {
    reset()
    edit({ id: item?.id, name: item?.name ?? "", template: messageFields(item?.template ?? draft) })
  }
  function update(body: Partial<TemplateBody>) {
    if (editor) edit({ ...editor, template: { ...editor.template, ...body } })
    warn("")
  }
  async function run(task: () => Promise<void>) {
    if (busy) return
    lock(true)
    warn("")
    notify("")
    try {
      await task()
    } catch (e) {
      warn(reason(e))
    } finally {
      lock(false)
    }
  }
  async function save() {
    if (!editor) return
    const { id, name, template } = editor
    const saved = await api<Entry>(id ? "templates/" + id : "templates", id ? "PUT" : "POST", {
      name,
      template,
    })
    choose(saved.id)
    refresh((n) => n + 1)
    notify("已保存「" + saved.name + "」")
  }
  async function remove() {
    if (!current) return
    await api("templates/" + current.id, "DELETE")
    choose()
    refresh((n) => n + 1)
    notify("已删除模板，草稿不变")
  }
  async function useTemplate(action: "preview" | "apply" | "send") {
    if (!current) return
    const variables = Object.fromEntries(current.variables.map((key) => [key, values.get(key) ?? ""]))
    const { message } = await api<{ message: Content }>("templates/preview", "POST", {
      template: current.template,
      variables,
    })
    if (action === "apply") return apply(messageFields(message))
    display(message)
    if (action === "send") {
      const report = await send(messageFields(message))
      if (report.results.some((item) => item.status === "pending" || item.status === "queued")) {
        notify("模板消息已受理，可在消息记录中查看投递结果。原草稿已保留。")
      } else if (report.success) {
        notify(report.replayed ? "原批次已送达，未重复发送。原草稿已保留。" : "模板消息已发送，原草稿已保留。")
      } else {
        const failed = report.results.filter((m) => m.status === "failed")
        const hint = report.persisted ? "请先核对消息记录。" : "请先核对接收端。"
        warn(failed.map((m) => m.channel + " · " + m.error).join("，") + "。" + hint)
      }
    }
  }

  if (loading) return <PanelLoading label="正在加载消息模板" />
  if (error) return <Alert text={error} />
  if (editor)
    return (
      <form
        className="fields"
        onSubmit={(e) => {
          e.preventDefault()
          void run(save)
        }}
      >
        <p className="muted">使用 $name 引用变量，使用 $$ 表示美元符号。保存后可填入变量并预览。</p>
        <Input
          label="模板名称"
          required
          maxLength={48}
          value={editor.name}
          placeholder="例如，部署结果"
          onChange={(e) => edit({ ...editor, name: e.target.value })}
        />
        <Input
          label="消息标题"
          value={editor.template.title}
          placeholder="$project 部署完成"
          onChange={(e) => update({ title: e.target.value })}
        />
        <Select<Format>
          label="正文格式"
          items={formats}
          value={editor.template.render_mode}
          onValueChange={(value) => value && update({ render_mode: value })}
        />
        <Textarea
          label="消息内容"
          rows={4}
          required={!editor.template.description.trim()}
          value={editor.template.content}
          placeholder="版本 $version 已部署到 $environment"
          onChange={(e) => update({ content: e.target.value })}
        />
        <Input
          label="摘要"
          value={editor.template.description}
          onChange={(e) => update({ description: e.target.value })}
        />
        <Input
          label="消息链接"
          value={editor.template.url}
          placeholder="https:// 或 $url"
          onChange={(e) => update({ url: e.target.value })}
        />
        <Alert text={problem} />
        <div className="inline-item wrap-items">
          <Button type="submit" variant="primary" loading={busy}>保存模板</Button>
          <Button
            type="button"
            disabled={busy}
            onClick={() => {
              reset()
              edit(undefined)
            }}
          >
            取消编辑
          </Button>
        </div>
      </form>
    )

  return (
    <div className="fields">
      {!current && <p className="muted">还没有模板。可从当前草稿新建，只保存消息内容、格式和链接。</p>}
      {current && (
        <Select<string>
          label="选择模板"
          value={String(current.id)}
          disabled={busy}
          items={data.map((t) => ({ value: String(t.id), label: t.name }))}
          onValueChange={(v) => v && choose(Number(v))}
        />
      )}
      <div className="inline-item wrap-items">
        <Button type="button" icon={Plus} disabled={busy} onClick={() => start()}>
          {draft.title || draft.content || draft.description ? "从草稿新建" : "新建模板"}
        </Button>
        {current && (
          <>
            <Button type="button" icon={PencilSimple} disabled={busy} onClick={() => start(current)}>
              编辑
            </Button>
            <Button
              type="button"
              icon={Trash}
              variant="ghost"
              disabled={busy}
              onClick={() => confirm(true)}
            >
              删除
            </Button>
          </>
        )}
      </div>
      {current && (removing ? (
        <div role="alert" className="inline-item wrap-items">
          <span>删除「{current.name}」后无法恢复。</span>
          <Button type="button" variant="destructive" loading={busy} onClick={() => void run(remove)}>
            确认删除
          </Button>
          <Button type="button" disabled={busy} onClick={() => confirm(false)}>取消</Button>
        </div>
      ) : (
        <>
          <details className="extra">
            <summary>查看模板原文</summary>
            <p className="body-text">
              {[current.template.title, current.template.description, current.template.content, current.template.url]
                .filter(Boolean).join("\n")}
            </p>
          </details>
          {current.variables.map((key) => (
            <Textarea
              key={key}
              rows={2}
              label={"$" + key}
              disabled={busy}
              value={values.get(key) ?? ""}
              onChange={(e) => {
                change(new Map(values).set(key, e.target.value))
                reset()
              }}
            />
          ))}
          {preview && <MessageBody message={preview} />}
          <p className="muted">
            {queued ? "异步发送到 " : "发送到 "}{draft.channels.join("、") || "（尚未选择通道）"}
            {draft.to && " · 接收人 " + draft.to}。套用后可在草稿中继续编辑。
          </p>
          <div className="inline-item wrap-items">
            <Button type="button" disabled={busy} onClick={() => void run(() => useTemplate("preview"))}>
              预览模板
            </Button>
            <Button type="button" disabled={busy} onClick={() => void run(() => useTemplate("apply"))}>
              套用到草稿
            </Button>
            <Button
              type="button"
              variant="primary"
              disabled={busy || !draft.channels.length}
              onClick={() => void run(() => useTemplate("send"))}
            >
              {queued ? "直接加入队列" : "直接发送"}
            </Button>
          </div>
        </>
      ))}
      {notice && <p role="status" className="notice positive">{notice}</p>}
      <Alert text={problem} />
    </div>
  )
}
