import { useEffect, useState } from "react"
import { Button, Empty, LayerDialog as Dialog, Select, Table } from "@cloudflare/kumo"
import { ArrowsClockwise } from "@phosphor-icons/react"
import { useRemote } from "../api"
import { useDialogState, type DialogVisibility } from "../hooks/useDialogState"
import {
  accountOptions, eventLabels, noticeLabels, perPage, resultLabels, type DnsEvent, type DnsIndex,
} from "../dns"
import { Alert, timestamp } from "./Common"
import { onRowClick, Pager, RecordDiff } from "./DnsControls"
import { ListPanel, ListSearch } from "./ListControls"
import { TableHeader } from "./TableHeader"
import { TableLoading } from "./TableLoading"
import { CopyValue } from "./Secrets"
import { TextAction } from "./TextAction"

function summary(event: DnsEvent) {
  if (event.action === "account" && event.zone) return "设置分组"
  const action = eventLabels[event.action]
  const row = event.details[0]
  const record = row?.after ?? row?.before
  if (record && event.total === 1) return action + " " + record.type
  if (event.total > 1) return action + " " + event.total + " 条"
  return action
}

function Details({ event, provider, close, visibility }: { visibility: DialogVisibility; event: DnsEvent; provider: string; close: () => void }) {
  return (
    <Dialog.Root {...visibility} onOpenChange={(v) => !v && close()}>
      <Dialog.Content size="lg" closeLabel="关闭">
        <Dialog.Title>变更详情</Dialog.Title>
        <Dialog.Body>
          <div className="fields">
            <div>
              <strong>{event.zone || event.account} · {summary(event)}</strong>
              <p className="muted">{provider} · {event.account} · {timestamp(event.at)}</p>
            </div>
            <div>
              <p>
                {resultLabels[event.status]}{event.total > 0 && " · 已完成 " + event.completed + " / " + event.total}
              </p>
              {event.error && <p className="dns-error">{event.error}</p>}
              {(event.status === "unknown" || event.status === "partial") && (
                <p className="muted">请先核对服务商当前记录，避免重复提交。</p>
              )}
            </div>
            <div>
              <p>推送通知 · {noticeLabels[event.notification]}</p>
              {event.notify_error && <p className="dns-error">{event.notify_error}</p>}
            </div>
            {event.expires_at && <p>域名到期时间 · {timestamp(event.expires_at)}</p>}
            {event.batch && <CopyValue label="消息批次" value={event.batch} />}
            {event.details.length > 0 && (
              <>
                <p className="muted">
                  {event.action === "external" ? "与上次同步相比" : "提交的变更"}，敏感记录值已隐藏。
                  {event.details.length < event.total && "仅展示其中 " + event.details.length + " 条。"}
                </p>
                <RecordDiff details={event.details} />
              </>
            )}
          </div>
        </Dialog.Body>
      </Dialog.Content>
    </Dialog.Root>
  )
}

export function DnsChanges({ index, revision }: { index: DnsIndex; revision: number }) {
  const [search, find] = useState("")
  const [query, filter] = useState("")
  const [status, select] = useState("all")
  const [account, choose] = useState("all")
  const [page, turn] = useState(1)
  const [load, refresh] = useState(0)
  const [detail, inspect, visibility] = useDialogState<DnsEvent>()
  useEffect(() => {
    if (search.trim() === query) return
    const timer = window.setTimeout(() => {
      filter(search.trim())
      turn(1)
    }, 250)
    return () => window.clearTimeout(timer)
  }, [query, search])

  const params = new URLSearchParams({ page: String(page), limit: String(perPage) })
  if (query) params.set("q", query)
  if (status !== "all") params.set("status", status)
  if (account !== "all") params.set("account_id", account)
  const { data, loading, error } = useRemote<{ total: number; items: DnsEvent[] }>(
    "dns/changes?" + params, revision + load,
  )
  useEffect(() => {
    if (!loading && data && !data.items.length && page > 1) turn(Math.max(1, Math.ceil(data.total / perPage)))
  }, [loading, data, page])
  useEffect(() => {
    if (loading || error || !data?.items.some((event) =>
      event.status === "pending" || ["pending", "queued", "sending"].includes(event.notification),
    )) return
    const timer = window.setTimeout(() => refresh((n) => n + 1), 15000)
    return () => window.clearTimeout(timer)
  }, [loading, data, error])
  return (
    <>
      <ListPanel toolbar={
        <div className="dns-toolbar">
          <ListSearch label="搜索域名、账号或主机记录" value={search} change={find} />
          <Select<string>
            aria-label="筛选账号" value={account} items={accountOptions(index.accounts)}
            onValueChange={(v) => { if (v) choose(v); turn(1) }}
          />
          <Select<string>
            aria-label="筛选结果" value={status} items={{ all: "全部结果", ...resultLabels }}
            onValueChange={(v) => { if (v) select(v); turn(1) }}
          />
          <span className="dns-spacer" />
          <Button icon={ArrowsClockwise} loading={loading} onClick={() => refresh((n) => n + 1)}>刷新变更</Button>
        </div>
      }>
        <Alert text={error} />
        {loading && !data && <TableLoading kind="changes" label="正在加载变更记录" />}
        {data && (data.items.length ? (
          <Table className="dns-table dns-history dns-clickable" layout="fixed">
            <TableHeader kind="changes" />
            <Table.Body>
              {data.items.map((e) => (
                <Table.Row key={e.id} onClick={onRowClick(() => inspect(e))}>
                  <Table.Cell><time>{timestamp(e.at)}</time></Table.Cell>
                  <Table.Cell>
                    {e.zone || e.account}
                    {e.zone && <p className="muted">{e.account}</p>}
                  </Table.Cell>
                  <Table.Cell>{summary(e)}</Table.Cell>
                  <Table.Cell>
                    <span className={e.status === "success" || e.status === "pending" ? "" : "dns-error"}>
                      {resultLabels[e.status]}
                    </span>
                    {e.total > 1 && <span className="muted"> {e.completed}/{e.total}</span>}
                  </Table.Cell>
                  <Table.Cell>
                    <span className={e.notification === "failed" ? "dns-error" : ""}>{noticeLabels[e.notification]}</span>
                  </Table.Cell>
                  <Table.Cell>
                    <TextAction aria-label={"查看 " + (e.zone || e.account) + " 的变更 #" + e.id} onClick={() => inspect(e)}>
                      查看
                    </TextAction>
                  </Table.Cell>
                </Table.Row>
              ))}
            </Table.Body>
          </Table>
        ) : (
          <Empty className="panel-empty" size="sm" title={params.size > 2 ? "没有匹配的变更" : "暂无变更记录"} />
        ))}
        {data && <Pager page={page} total={data.total} select={turn} unit="条变更" />}
      </ListPanel>
      {detail && (
        <Details
          visibility={visibility}
          event={data?.items.find((item) => item.id === detail.id) ?? detail} close={() => inspect(undefined)}
          provider={index.providers.find((p) => p.key === detail.provider)?.name ?? detail.provider}
        />
      )}
    </>
  )
}
