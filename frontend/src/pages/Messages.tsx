import { useEffect, useState } from "react"
import { RowLoading } from "../components/Loading"
import { Button, Input, LayerCard, LayerDialog as Dialog, Select, Table } from "@cloudflare/kumo"
import { ArrowRight, CaretLeft, CaretRight, Tray } from "@phosphor-icons/react"
import { useRemote, type History, type Message, type Channel } from "../api"
import { Alert, ChannelName, StatusBadge, statusLabels, timestamp } from "../components/Common"

interface Props {
  channels: Channel[]
  revision: number
  more?: () => void
  resend: (msg: Message, channel: Channel) => void
}

export function Messages({ channels, revision, more, resend }: Props) {
  const [detail, inspect] = useState<Message>()
  const [search, setSearch] = useState("")
  const [status, setStatus] = useState("all")
  const [page, setPage] = useState(1)
  const [term, setTerm] = useState("")
  useEffect(() => {
    const id = setTimeout(() => {
      setTerm(search.trim())
      setPage(1)
    }, 250)
    return () => clearTimeout(id)
  }, [search])
  const params = new URLSearchParams({
    page: String(page),
    limit: more ? "5" : "20",
    q: term,
    status: status === "all" ? "" : status,
  })
  const { data, error, loading } = useRemote<History>("messages?" + params, revision)
  const active = channels.find((c) => c.id === detail?.channel_id && c.enabled)
  const pages = Math.max(1, Math.ceil((data?.total ?? 0) / 20))
  return (
    <>
      <LayerCard>
        <LayerCard.Secondary className="panel-head">
          {more ? (
            <>
              <h2>最近消息</h2>
              <button className="inline-item text-action" onClick={more}>
                查看全部
                <ArrowRight />
              </button>
            </>
          ) : (
            <div className="filters">
              <Input
                aria-label="搜索消息"
                type="search"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="搜索标题、正文或通道"
              />
              <Select<string>
                aria-label="筛选状态"
                value={status}
                items={{ all: "全部状态", ...statusLabels }}
                onValueChange={(v) => {
                  if (v) {
                    setStatus(v)
                    setPage(1)
                  }
                }}
              />
            </div>
          )}
        </LayerCard.Secondary>
        <LayerCard.Primary className="flush">
          <Alert text={error} />
          {loading && !data ? (
            <RowLoading label="正在加载消息" />
          ) : data?.items.length ? (
            <Table className="messages" layout="fixed">
              <Table.Header>
                <Table.Row>
                  {["消息标题", "推送通道", "状态", "发送时间", ""].map((h) => (
                    <Table.Head key={h}>{h}</Table.Head>
                  ))}
                </Table.Row>
              </Table.Header>
              <Table.Body>
                {data.items.map((msg) => {
                  const title = msg.title || msg.content.split("\n")[0] || "无标题"
                  return (
                    <Table.Row key={msg.id} onClick={() => inspect(msg)}>
                      <Table.Cell>
                        <button
                          className="message-title truncate-text"
                          title={title}
                          aria-label={"查看消息 " + title}
                        >
                          {title}
                        </button>
                      </Table.Cell>
                      <Table.Cell>
                        <ChannelName kind={msg.kind} name={msg.channel} />
                      </Table.Cell>
                      <Table.Cell>
                        <StatusBadge status={msg.status} />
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
              <div className="empty">
                <Tray size={28} />
                {term || status !== "all" ? "没有匹配的消息" : "暂无消息，发送到本地收件箱即可试用。"}
              </div>
            )
          )}
          {!more && data && (
            <div className="pagination">
              <span>共 {data.total} 条</span>
              <Button
                shape="square"
                aria-label="上一页"
                disabled={page <= 1}
                icon={CaretLeft}
                onClick={() => setPage(page - 1)}
              />
              {page} / {pages}
              <Button
                shape="square"
                aria-label="下一页"
                disabled={page >= pages}
                icon={CaretRight}
                onClick={() => setPage(page + 1)}
              />
            </div>
          )}
        </LayerCard.Primary>
      </LayerCard>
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
                  <StatusBadge status={detail.status} />
                  <time>{timestamp(detail.created_at)}</time>
                </div>
                {detail.title && <h2>{detail.title}</h2>}
                <p className="body-text">{detail.content}</p>
                <Alert text={detail.error || ""} />
                {!active && <p className="muted">原通道已删除或停用。</p>}
                {active && active.name !== detail.channel && <p>通道已更名为「{active.name}」。</p>}
              </div>
            )}
          </Dialog.Body>
          <Dialog.Actions dismissLabel="关闭">
            <Dialog.Action
              disabled={!active || detail?.status === "pending"}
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
    </>
  )
}
