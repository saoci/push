import { useState } from "react"
import { Badge, Button, Checkbox, LayerDialog as Dialog } from "@cloudflare/kumo"
import { api, reason, useRemote, type Batch, type Counts, type Message } from "../api"
import { Alert, ChannelName, StatusBadge, timestamp } from "./Common"
import { CopyValue } from "./Secrets"
import { Line, RowLoading } from "./Loading"
import { TextAction } from "./TextAction"

export function BatchState({ counts }: { counts: Counts }) {
  const done = counts.success + counts.failed === counts.total
  if (!done) return <Badge variant="info">投递中</Badge>
  if (!counts.failed) return <Badge variant="success">全部成功</Badge>
  return <Badge variant={counts.success ? "secondary" : "error"}>{counts.success ? "部分成功" : "未确认成功"}</Badge>
}

export function DeliveryInfo({ message }: { message: Message }) {
  const m = message
  return (
    <div className="delivery-info">
      {m.completed_at != null && (
        <p className="muted">
          结束于 {timestamp(m.completed_at)}
          {m.duration_ms != null && " · 耗时 " + m.duration_ms + " 毫秒"}
        </p>
      )}
      {m.error && <p>{m.error}</p>}
      {m.diagnostic && (
        <p className="muted">
          {m.diagnostic.hint}。{m.diagnostic.retry_recommended && !m.retry_uuid ? "恢复后可重试。" : ""}
        </p>
      )}
    </div>
  )
}

interface Props {
  uuid: string
  revision: number
  refresh: () => void
  open: (uuid: string) => void
  close: () => void
  inspect: (m: Message) => void
}

export function BatchDetails({ revision, ...props }: Props) {
  const remote = useRemote<Batch>("batches/" + props.uuid, revision)
  return <BatchDialog key={props.uuid} {...props} {...remote} />
}

type DialogProps = Omit<Props, "revision"> & { data?: Batch; loading: boolean; error: string }

export function BatchDialog({ uuid, refresh, open, close, inspect, data, loading, error }: DialogProps) {
  const [selection, select] = useState<number[]>()
  const [confirmed, confirm] = useState<number[]>()
  const [busy, saving] = useState(false)
  const [problem, report] = useState("")
  const eligible = data?.retryable_ids ?? []
  const ids = selection ? selection.filter((id) => eligible.includes(id)) : eligible
  const first = data?.items[0]
  const total = (data?.items.length ?? 0) + (data?.removed ?? 0)
  const success = (data?.items.filter((m) => m.status === "success").length ?? 0) +
    (data?.removed ?? 0) - (data?.removed_failed ?? 0)
  const failed = (data?.items.filter((m) => m.status === "failed").length ?? 0) + (data?.removed_failed ?? 0)
  const pending = total - success - failed
  async function retry() {
    if (!confirmed || busy) return
    saving(true)
    report("")
    try {
      const child = await api<{ uuid: string }>("batches/" + uuid + "/retry", "POST", { ids: confirmed })
      refresh()
      open(child.uuid)
    } catch (e) {
      report(reason(e))
      confirm(undefined)
      refresh()
    } finally {
      saving(false)
    }
  }
  return (
    <Dialog.Root open onOpenChange={(v) => !v && close()} dismissDisabled={busy}>
      <Dialog.Content size="lg" closeLabel="关闭">
        <Dialog.Title>批次详情</Dialog.Title>
        <Dialog.Body>
          <div className="fields">
            <Alert text={error || problem} />
            {loading && !data && (
              <>
                <Line width="55%" />
                <div className="inline-item">
                  成功 <Line width={28} /> · 未确认成功 <Line width={28} />
                </div>
                <CopyValue label="批次 UUID" value={uuid} />
                <RowLoading label="正在加载批次" />
              </>
            )}
            {data && first && (
              <>
                <div>
                  <h2 className="truncate-text">{first.title || first.content.split("\n")[0] || "无标题"}</h2>
                  <div className="inline-item wrap-items">
                    <BatchState counts={{ total, success, failed }} />
                    <span>成功 {success} · 未确认成功 {failed}{pending ? " · 进行中 " + pending : ""}</span>
                    <time>{timestamp(first.created_at)}</time>
                  </div>
                </div>
                <CopyValue label="批次 UUID" value={uuid} />
                {first.retry_of && (
                  <TextAction disabled={busy} onClick={() => open(first.retry_of!)}>
                    查看原批次
                  </TextAction>
                )}
                {!!data.removed && (
                  <p className="muted">汇总包含 {data.removed} 条已删除记录，其中 {data.removed_failed} 条未确认成功。</p>
                )}
                <div className="batch-items">
                  {data.items.map((item) => (
                    <div key={item.id} className="batch-item">
                      <div className="inline-item wrap-items">
                        {eligible.includes(item.id) && (
                          <Checkbox
                            aria-label={"重试目标 " + item.id}
                            checked={ids.includes(item.id)}
                            disabled={!!confirmed}
                            onCheckedChange={(checked) =>
                              select(checked ? [...ids, item.id] : ids.filter((id) => id !== item.id))
                            }
                          />
                        )}
                        <TextAction
                          disabled={busy}
                          className="inline-item"
                          onClick={() => inspect(item)}
                          aria-label={"查看消息详情 " + item.channel + (item.to ? " · " + item.to : "")}
                        >
                          <ChannelName name={item.channel} kind={item.kind} />
                          {item.to && <span>· {item.to}</span>}
                        </TextAction>
                        <StatusBadge message={item} />
                        {item.retry_uuid && (
                          <TextAction
                            aria-label={"查看重试批次 " + item.channel + (item.to ? " · " + item.to : "")}
                            disabled={busy} onClick={() => open(item.retry_uuid!)}
                          >
                            查看重试批次
                          </TextAction>
                        )}
                      </div>
                      <DeliveryInfo message={item} />
                      {!pending && item.failure_kind === "rejected" && !item.retry_uuid && !eligible.includes(item.id) && (
                        <p className="muted">无法核对原配置或记录保存已关闭，暂不可重试。</p>
                      )}
                    </div>
                  ))}
                </div>
                {confirmed ? (
                  <div className="fields">
                    <p role="status">确认按原通道和接收人重试选中的 {confirmed.length} 项？重试将创建新批次，原有记录会保留。</p>
                    <Button disabled={busy} onClick={() => confirm(undefined)}>返回选择</Button>
                  </div>
                ) : (
                  <p className="muted">
                    {pending ? "本批次仍在投递，请等待全部完成。" : "仅可重试明确失败且原配置未变的目标。部分送达或结果未知时，请先核对接收情况。"}
                  </p>
                )}
              </>
            )}
          </div>
        </Dialog.Body>
        <Dialog.Actions dismissLabel="关闭">
          <Dialog.Action
            loading={busy}
            disabled={!!error || !ids.length || !!confirmed?.some((id) => !eligible.includes(id))}
            onClick={() => confirmed ? void retry() : confirm([...ids])}
          >
            {confirmed ? "确认重试" : "重试明确失败项" + (ids.length ? " (" + ids.length + ")" : "")}
          </Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
