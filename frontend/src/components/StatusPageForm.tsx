import { useContext, useRef, useState } from "react"
import { Button, ButtonGroup, Input, LayerDialog as Dialog, Select, Switch, Textarea } from "@cloudflare/kumo"
import { ArrowDown, ArrowUp, Plus, Trash, UploadSimple } from "@phosphor-icons/react"
import { api, reason } from "../api"
import { formats, readLogo } from "../logo"
import { kindLabel, type Monitor } from "../monitors"
import { statusPath, type Announcement, type PageConfig, type PageService, type StatusPage } from "../statusPages"
import { defaultLogo, SiteContext } from "./Brand"
import { Alert, timestamp } from "./Common"

interface Props {
  page?: StatusPage
  monitors: Monitor[]
  close: () => void
  saved: (result: StatusPage) => void
}

interface ServicesProps {
  monitors: Monitor[]
  services: PageService[]
  change: (next: PageService[]) => void
}

function Services({ monitors, services, change }: ServicesProps) {
  const [selected, select] = useState<string | null>(null)
  const included = new Set(services.map((s) => s.monitor_id))
  const available = monitors.filter((m) => !included.has(m.id))
  const active = available.find((m) => String(m.id) === selected)

  function move(index: number, step: number) {
    const next = [...services]
    const [item] = next.splice(index, 1)
    next.splice(index + step, 0, item)
    change(next)
  }

  function update(index: number, patch: Partial<PageService>) {
    change(services.map((s, i) => i === index ? { ...s, ...patch } : s))
  }

  return (
    <section className="status-editor-section">
      <h2>服务与分组</h2>
      <p className="muted">只在本页展示所选服务。公开名称由你填写，访客能看到检测类型、状态和历史统计。</p>
      <div className="member-picker">
        <Select<string>
          aria-label="选择监控"
          placeholder={available.length ? "选择监控" : monitors.length ? "已选全部监控" : "请先添加监控"}
          value={active ? selected : null}
          disabled={!available.length}
          items={Object.fromEntries(available.map((m) => [String(m.id), m.config.name + " · " + kindLabel[m.config.kind] + " #" + m.id]))}
          onValueChange={select}
        />
        <Button
          type="button"
          icon={Plus}
          disabled={!active}
          onClick={() => {
            if (!active) return
            change([...services, { monitor_id: active.id, name: "", group: "" }])
            select(null)
          }}
        >
          添加服务
        </Button>
      </div>
      {!!services.length && (
        <p className="muted">同名分组会合并，分组按首次出现的顺序排列。分组留空时按检测类型归类。</p>
      )}
      {services.map((s, index) => {
        const monitor = monitors.find((m) => m.id === s.monitor_id)
        const label = (monitor?.config.name ?? "监控不可用") + " #" + s.monitor_id
        return (
          <div className="status-editor-row" key={s.monitor_id}>
            <div className="inline-item between">
              <strong>{label}</strong>
              <ButtonGroup aria-label={"调整 " + label}>
                <Button
                  type="button"
                  icon={ArrowUp}
                  shape="square"
                  variant="ghost"
                  aria-label={"上移 " + label}
                  title="上移"
                  disabled={index === 0}
                  onClick={() => move(index, -1)}
                />
                <Button
                  type="button"
                  icon={ArrowDown}
                  shape="square"
                  variant="ghost"
                  aria-label={"下移 " + label}
                  title="下移"
                  disabled={index === services.length - 1}
                  onClick={() => move(index, 1)}
                />
                <Button
                  type="button"
                  icon={Trash}
                  shape="square"
                  variant="ghost"
                  aria-label={"移除 " + label}
                  title="移除服务"
                  onClick={() => change(services.filter((_, i) => i !== index))}
                />
              </ButtonGroup>
            </div>
            <div className="form-pair">
              <Input
                name={"service-name-" + s.monitor_id}
                label="公开名称"
                required
                value={s.name}
                maxLength={80}
                placeholder="例如，网站首页"
                onChange={(e) => update(index, { name: e.target.value })}
              />
              <Input
                name={"service-group-" + s.monitor_id}
                label="分组"
                value={s.group}
                maxLength={60}
                placeholder="按检测类型归类"
                onChange={(e) => update(index, { group: e.target.value })}
              />
            </div>
          </div>
        )
      })}
    </section>
  )
}

function localTime(seconds: number | null) {
  return seconds === null ? "" : timestamp(seconds).replace(" ", "T")
}

function announcement(fields: FormData, id: number): Announcement {
  const get = (key: string) => String(fields.get(key + "-" + id) ?? "").trim()
  const time = (key: string) => {
    const value = get(key)
    if (!value) return null
    const seconds = new Date(value).getTime() / 1000
    if (!Number.isInteger(seconds) || seconds < 0 || seconds > 253402300799) throw new Error("请检查公告展示时间")
    return seconds
  }
  const title = get("announcement-title")
  const content = get("announcement-content")
  if (!title || !content) throw new Error("请填写公告标题与内容")
  const start = time("start")
  const end = time("end")
  if (start !== null && end !== null && start >= end) throw new Error("公告的结束展示时间应晚于开始展示时间")
  return { title, content, start, end }
}

export function StatusPageForm({ page, monitors, close, saved }: Props) {
  const { site } = useContext(SiteContext)
  const primary = page?.id === 1
  const [slug, setSlug] = useState(page?.slug ?? "")
  const [logo, setLogo] = useState(page?.logo ?? "")
  const [published, publish] = useState(page?.published ?? false)
  const [services, setServices] = useState(page?.services ?? [])
  const [notices, setNotices] = useState(() => (page?.announcements ?? []).map((item, id) => ({ id, item })))
  const nextId = useRef(notices.length)
  const picker = useRef<HTMLInputElement>(null)
  const [busy, setBusy] = useState<"reading" | "saving">()
  const [problem, report] = useState("")

  async function choose(file: File) {
    setBusy("reading")
    report("")
    try {
      setLogo(await readLogo(file))
    } catch (e) {
      report(reason(e))
    } finally {
      setBusy(undefined)
    }
  }

  async function save(form: HTMLFormElement) {
    if (busy) return
    setBusy("saving")
    report("")
    try {
      const fields = new FormData(form)
      const title = String(fields.get("title") ?? "").trim()
      if (!title) throw new Error("请填写页面标题")
      if (!primary && !/^[a-z0-9]([a-z0-9-]{0,46}[a-z0-9])?$/.test(slug))
        throw new Error("地址短名称限 1 至 48 位小写字母、数字和短横线，首尾不能使用短横线")
      if (services.some((s) => !s.name.trim())) throw new Error("请为每个服务填写公开名称")
      const config: PageConfig = {
        slug: primary ? "" : slug,
        title,
        logo,
        published: primary || published,
        services: services.map((s) => ({ monitor_id: s.monitor_id, name: s.name.trim(), group: s.group.trim() })),
        announcements: notices.map(({ id }) => announcement(fields, id)),
      }
      const result = page
        ? await api<StatusPage>("status-pages/" + page.id, "PUT", { ...config, revision: page.revision })
        : await api<StatusPage>("status-pages", "POST", config)
      saved(result)
    } catch (e) {
      report(reason(e))
      setBusy(undefined)
    }
  }

  return (
    <Dialog.Root open onOpenChange={(v) => !v && close()} dismissDisabled={!!busy}>
      <Dialog.Content size="lg" closeLabel="关闭">
        <Dialog.Title>{primary ? "编辑默认状态页" : page ? "编辑状态页" : "新建状态页"}</Dialog.Title>
        <Dialog.Body>
          <form
            id="status-page"
            className="fields"
            onSubmit={(e) => {
              e.preventDefault()
              void save(e.currentTarget)
            }}
          >
            <div className="form-pair">
              <Input name="title" label="页面标题" maxLength={80} required defaultValue={page?.title} placeholder="例如，网站与接口" />
              {primary ? (
                <Input label="默认页地址" readOnly value="/status" />
              ) : (
                <Input
                  name="slug"
                  label="地址短名称"
                  placeholder="web"
                  autoCapitalize="none"
                  spellCheck={false}
                  value={slug}
                  onChange={(e) => setSlug(e.target.value)}
                  maxLength={48}
                  required
                />
              )}
            </div>
            {primary ? (
              <p className="muted">默认页始终公开。这里的公开名称与监控表单同步。</p>
            ) : (
              <p className="muted">
                公开地址 <code>{statusPath(slug || "web")}</code>。使用小写字母、数字和短横线。
                {page?.published && page.slug !== slug && "更改后原地址立即失效。"}
              </p>
            )}
            <div className="inline-item wrap-items status-logo">
              <img width={32} height={32} alt="" src={logo || site?.logo || defaultLogo} />
              <span className="muted">{logo ? "本页 Logo" : "沿用站点 Logo"}</span>
              <input
                type="file"
                ref={picker}
                hidden
                accept={formats.join(",")}
                aria-label="状态页 Logo"
                onChange={(e) => {
                  const file = e.target.files?.[0]
                  e.target.value = ""
                  if (file) void choose(file)
                }}
              />
              <Button type="button" icon={UploadSimple} disabled={!!busy} loading={busy === "reading"} onClick={() => picker.current?.click()}>
                更换 Logo
              </Button>
              {logo && <Button type="button" variant="ghost" disabled={!!busy} onClick={() => setLogo("")}>恢复站点 Logo</Button>}
            </div>
            <Services monitors={monitors} services={services} change={setServices} />
            <section className="status-editor-section">
              <div className="inline-item between wrap-items">
                <h2>维护公告</h2>
                <Button
                  type="button"
                  icon={Plus}
                  disabled={notices.length >= 20}
                  onClick={() => setNotices([...notices, { id: nextId.current++, item: { title: "", content: "", start: null, end: null } }])}
                >
                  添加公告
                </Button>
              </div>
              <p className="muted">最多 20 条，仅在本页展示，不会暂停检测。时间按本地时区填写，留空即不限。</p>
              {notices.map(({ id, item }, i) => (
                <div className="status-editor-row" key={id}>
                  <div className="inline-item between">
                    <strong>公告 {i + 1}</strong>
                    <Button
                      type="button"
                      icon={Trash}
                      variant="ghost"
                      size="sm"
                      aria-label={"移除公告 " + (i + 1)}
                      onClick={() => setNotices(notices.filter((n) => n.id !== id))}
                    >
                      移除
                    </Button>
                  </div>
                  <Input name={"announcement-title-" + id} label="公告标题" maxLength={80} required defaultValue={item.title} />
                  <Textarea name={"announcement-content-" + id} label="公告内容" rows={3} maxLength={2000} required defaultValue={item.content} />
                  <div className="form-pair">
                    <Input name={"start-" + id} label="开始展示" type="datetime-local" step={1} defaultValue={localTime(item.start)} />
                    <Input name={"end-" + id} label="结束展示" type="datetime-local" step={1} defaultValue={localTime(item.end)} />
                  </div>
                </div>
              ))}
            </section>
            {!primary && (
              <>
                <Switch label="发布状态页" checked={published} onCheckedChange={publish} />
                <p className="muted">
                  {published ? "任何人都能通过此链接查看服务状态和展示中的公告。" :
                    page?.published ? "保存后将下线该状态页，访客无法继续查看。" : "草稿仅管理员可见。"}
                </p>
              </>
            )}
            <Alert text={problem} />
          </form>
        </Dialog.Body>
        <Dialog.Actions dismissLabel="取消">
          <Dialog.Action type="submit" form="status-page" disabled={!!busy} loading={busy === "saving"}>
            {published ? page?.published ? "保存" : "保存并发布" : page?.published ? "保存并下线" : "保存草稿"}
          </Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
