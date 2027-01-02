import { useEffect, useState } from "react"
import { MessageBody } from "../components/MessageBody"
import { CopyValue } from "../components/Secrets"
import { BatchDetails, BatchState, DeliveryInfo } from "../components/BatchDetails"
import { Sharing } from "../components/Sharing"
import { HistoryFilters, emptyFilters, appendFilters } from "../components/HistoryFilters"
import { ListPagination, ListPanel, ListSearch, ViewAll } from "../components/ListControls"
import { TableHeader } from "../components/TableHeader"
import { TableLoading } from "../components/TableLoading"
import {
  Button, Checkbox, Empty, LayerDialog as Dialog,
  Select, Switch, Table,
} from "@cloudflare/kumo"
import { CaretRight, Tray, Trash } from "@phosphor-icons/react"
import { api, reason, useRemote, type History, type Message, type Channel } from "../api"
import { Alert, ChannelName, notify, StatusBadge, statusLabels, timestamp } from "../components/Common"

interface Props {
  channels: Channel[]
  filterChannels: Channel[]
  shareHours: number | null
  revision: number
  live: boolean
  refresh: () => void
  recent?: boolean
  resend: (msg: Message, channel: Channel) => void
}

export default function Messages({ channels, filterChannels, shareHours, revision, recent, resend, live, refresh }: Props) {
  const [grouped, group] = useState(false)
  const [batch, openBatch] = useState("")
  const [advanced, expand] = useState(false)
  const [filters, filter] = useState(emptyFilters)
  const [resetKey, resetForm] = useState(0)
  const [filterError, warn] = useState("")
  const filterCount = Object.entries(filters).filter(([key, value]) => value !== emptyFilters[key as keyof typeof emptyFilters]).length
  const [detail, inspect] = useState<Message>()
  const [remove, ask] = useState<Message | "clear">()
  const [problem, setProblem] = useState("")
  const [busy, working] = useState(false)
  const [age, setAge] = useState("30")
  const [search, setSearch] = useState("")
  const [status, setStatus] = useState("all")
  const [page, setPage] = useState(1)
  const [term, setTerm] = useState("")
  const [confirmed, confirm] = useState(false)
  useEffect(() => {
    const id = setTimeout(() => {
      setTerm(search.trim())
      setPage(1)
    }, 250)
    return () => clearTimeout(id)
  }, [search])
  const params = new URLSearchParams({
    page: String(page),
    limit: recent ? "5" : "20",
    q: term,
    status: status === "all" ? "" : status,
  })
  if (grouped) params.set("grouped", "true")
  appendFilters(params, filters)
  const { data, error, loading } = useRemote<History>("messages?" + params, revision)
  const active = channels.find((c) => c.id === detail?.channel_id && c.enabled)
  const pages = Math.max(1, Math.ceil((data?.total ?? 0) / 20))
  const recordId = detail?.id
  useEffect(() => {
    confirm(false)
  }, [recordId])
  useEffect(() => {
    if (!recordId) return
    let active = true
    void api<Message>("messages/" + recordId)
      .then((m) => {
        if (active) inspect(m)
      })
      .catch((err) => {
        if (active) {
          inspect(undefined)
          notify("无法加载消息详情", reason(err))
        }
      })
    return () => {
      active = false
    }
  }, [recordId, revision])
  useEffect(() => {
    if (data && page > pages) setPage(pages)
  }, [data, page, pages])
  async function clear() {
    if (!remove || busy) return
    working(true)
    setProblem("")
    try {
      if (remove === "clear") {
        const result = await api<{ deleted: number }>("messages?confirm=delete&days=" + age, "DELETE")
        notify("已清理 " + result.deleted + " 条记录")
        setPage(1)
      } else {
        await api("messages/" + remove.id, "DELETE")
        notify("记录已删除")
        inspect(undefined)
      }
      ask(undefined)
      refresh()
    } catch (e) {
      setProblem(reason(e))
    } finally {
      working(false)
    }
  }
  const finished = detail?.status === "failed" || detail?.status === "success"
  const uncertain = detail?.failure_kind === "unknown" || detail?.failure_kind === "partial"
  return (
    <>
      <ListPanel toolbar={recent ? (
        <>
          <h2>最近消息</h2>
          <ViewAll href="#messages" label="查看全部消息" />
        </>
      ) : (
        <div className="filters history-filters">
          <ListSearch
            label="搜索消息" placeholder="搜索标题、正文、通道或编号"
            value={search} change={setSearch}
            filters={{ label: "搜索和筛选消息", count: filterCount, open: advanced, toggle: () => expand(!advanced) }}
          />
          <Select<string>
            aria-label="筛选状态"
            value={status}
            items={{ all: "全部状态", ...statusLabels, failed: "全部失败项" }}
            onValueChange={(v) => {
              if (v) {
                setStatus(v)
                setPage(1)
              }
            }}
          />
          <Switch
            label="按批次"
            checked={grouped}
            onCheckedChange={(v) => { group(v); setPage(1) }}
          />
          <span className="inline-item muted">
            <span className={"dot " + (live ? "success" : "")} />
            {live ? "实时更新" : "定时刷新"}
          </span>
          <Button
            icon={Trash}
            onClick={() => {
              ask("clear")
              setAge("30")
              setProblem("")
            }}
          >
            清理记录
          </Button>
        </div>
      )}>
        {!recent && advanced && (
          <HistoryFilters
            key={resetKey}
            channels={filterChannels}
            filters={filters}
            apply={(values) => {
              if (values.start && values.end && values.start > values.end)
                return warn("开始日期不能晚于结束日期")
              warn("")
              filter(values)
              setPage(1)
            }}
            reset={() => {
              filter(emptyFilters)
              warn("")
              setStatus("all")
              setSearch("")
              setTerm("")
              setPage(1)
              resetForm((n) => n + 1)
            }}
          />
        )}
        <Alert text={(advanced && filterError) || error} />
        {loading && !data ? (
          <TableLoading kind={recent ? "recent" : "messages"} grouped={grouped} label="正在加载消息" />
        ) : data?.items.length ? (
          <Table className="messages" layout="fixed">
            <TableHeader kind={recent ? "recent" : "messages"} grouped={grouped} />
            <Table.Body>
              {data.items.map((msg) => {
                const counts = data.batches?.[msg.uuid]
                const title = msg.title || msg.content.split("\n")[0] || "无标题"
                return (
                  <Table.Row key={msg.id} onClick={() => counts ? openBatch(msg.uuid) : inspect(msg)}>
                    <Table.Cell>
                      <Button
                        variant="ghost"
                        className="message-title"
                        title={title}
                        aria-label={(counts ? "查看批次 " : "查看消息 ") + title}
                      >
                        <span className="truncate-text">{title}</span>
                      </Button>
                    </Table.Cell>
                    <Table.Cell>
                      {counts ? (
                        <span className="truncate-text">{counts.success} / {counts.total} 成功</span>
                      ) : <ChannelName kind={msg.kind} name={msg.channel} showLogo={!recent} />}
                    </Table.Cell>
                    <Table.Cell>
                      {counts ? <BatchState counts={counts} /> : <StatusBadge message={msg} iconOnly={recent} />}
                    </Table.Cell>
                    <Table.Cell>{timestamp(msg.created_at)}</Table.Cell>
                    <Table.Cell>
                      <CaretRight aria-hidden />
                    </Table.Cell>
                  </Table.Row>
                )
              })}
            </Table.Body>
          </Table>
        ) : (
          !error && (
            <Empty
              className="panel-empty"
              size="sm"
              icon={<Tray size={28} />}
              title={term || filterCount || status !== "all" ? "没有匹配的消息" : "暂无消息"}
              description={term || filterCount || status !== "all" ? "请更改搜索词或筛选条件。" : "发送到本地收件箱即可试用。"}
            />
          )
        )}
        {!recent && data && (
          <ListPagination
            label="消息分页" page={page} select={setPage} perPage={20}
            total={data.total} unit={grouped ? "批" : "条"}
          />
        )}
      </ListPanel>
      {batch && (
        <BatchDetails
          key={batch}
          uuid={batch}
          revision={revision}
          refresh={refresh}
          close={() => openBatch("")}
          open={openBatch}
          inspect={(msg) => { openBatch(""); inspect(msg) }}
        />
      )}
      <Dialog.Root
        open={!!detail}
        onOpenChange={(v) => {
          if (!v) inspect(undefined)
        }}
      >
        <Dialog.Content closeLabel="关闭">
          <Dialog.Title>消息详情</Dialog.Title>
          <Dialog.Body>
            {detail && (
              <div className="fields">
                <div className="inline-item wrap-items">
                  <ChannelName kind={detail.kind} name={detail.channel} />
                  <StatusBadge message={detail} />
                  <time>{timestamp(detail.created_at)}</time>
                </div>
                <MessageBody message={detail} />
                {detail.to && <p>接收人　{detail.to}</p>}
                <DeliveryInfo message={detail} />
                {detail.uuid && (
                  <>
                    <CopyValue label="批次 UUID" value={detail.uuid} />
                    <div className="inline-item wrap-items">
                      <Button onClick={() => { inspect(undefined); openBatch(detail.uuid) }}>查看批次</Button>
                      {detail.retry_of && (
                        <Button variant="ghost" onClick={() => { inspect(undefined); openBatch(detail.retry_of!) }}>查看原批次</Button>
                      )}
                      {detail.retry_uuid && (
                        <Button variant="ghost" onClick={() => { inspect(undefined); openBatch(detail.retry_uuid!) }}>查看重试批次</Button>
                      )}
                    </div>
                  </>
                )}
                {shareHours !== null && (
                  <Sharing
                    key={detail.id}
                    item={detail}
                    defaultHours={shareHours}
                    refresh={(updated) => {
                      inspect((prev) => prev?.id === updated.id ? updated : prev)
                      refresh()
                    }}
                  />
                )}
                <div>
                  <Button
                    icon={Trash}
                    variant="ghost"
                    disabled={!finished}
                    onClick={() => {
                      setProblem("")
                      ask(detail)
                      inspect(undefined)
                    }}
                  >
                    删除记录
                  </Button>
                </div>
                {!active && <p className="muted">原通道当前不可用。</p>}
                {active && (uncertain || detail.retry_uuid) && (
                  <Checkbox
                    label="消息可能已送达。我已核对接收情况，仍需编辑后发送。"
                    checked={confirmed}
                    onCheckedChange={confirm}
                  />
                )}
                {active && active.name !== detail.channel && <p>通道已更名为「{active.name}」。</p>}
              </div>
            )}
          </Dialog.Body>
          <Dialog.Actions dismissLabel="关闭">
            <Dialog.Action
              disabled={!active || !finished || (!!(uncertain || detail?.retry_uuid) && !confirmed)}
              onClick={() => {
                if (detail && active) {
                  inspect(undefined)
                  resend(detail, active)
                }
              }}
            >
              重新发送
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Root>
      <Dialog.Alert
        open={!!remove}
        onOpenChange={(v) => {
          if (!v) {
            ask(undefined)
            setProblem("")
          }
        }}
        dismissDisabled={busy}
      >
        <Dialog.Content size="sm" closeLabel="关闭">
          <Dialog.Title>{remove === "clear" ? "清理消息记录" : "删除记录"}</Dialog.Title>
          <Dialog.Body>
            <div className="fields">
              {remove === "clear" ? (
                <>
                  <Select<string>
                    label="清理范围"
                    value={age}
                    items={{ "30": "30 天前", "7": "7 天前", "1": "1 天前", "0": "全部已完成记录" }}
                    onValueChange={(v) => v && setAge(v)}
                  />
                  <p>清理将作用于所有通道，不受当前搜索或筛选影响。排队和投递中的消息将保留。</p>
                </>
              ) : (
                <p>将删除记录 #{remove?.id}，已送出的消息不会撤回。</p>
              )}
              <p>删除后无法恢复，相关分享链接将失效。</p>
              <Alert text={problem} />
            </div>
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action variant="destructive" onClick={() => void clear()} loading={busy}>
              {remove === "clear" ? "确认清理" : "确认删除"}
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Alert>
    </>
  )
}
