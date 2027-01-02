import { useEffect, useMemo, useState } from "react"
import { Button, Checkbox, Combobox, DropdownMenu as Menu, Empty, Link, Select, Table } from "@cloudflare/kumo"
import { ArrowsClockwise, Copy, Pause, Play, Plus, Trash } from "@phosphor-icons/react"
import { useRemote } from "../api"
import { useDialogState } from "../hooks/useDialogState"
import {
  changeLimit, matches, resultLabels, type DnsDomain, type DnsRecord, type DnsRecordPage, type DnsResult,
} from "../dns"
import { Alert, notify, timestamp } from "./Common"
import { More, onRowClick, Pager, slicePage } from "./DnsControls"
import { DnsRecordForm, type EditRecords } from "./DnsRecordForm"
import { ListPanel, ListSearch } from "./ListControls"
import { TableHeader } from "./TableHeader"
import { TableLoading } from "./TableLoading"
import { TextAction } from "./TextAction"

interface Props {
  zones: DnsDomain[]
  selected?: number
  select: (id?: number) => void
  revision: number
  blocked: boolean
  reload: () => void
  addAccount: () => void
  hasAccounts: boolean
}

function ZonePicker({ zones, selected, select }: Pick<Props, "zones" | "selected" | "select">) {
  const zone = zones.find((item) => item.id === selected)
  return (
    <Combobox<DnsDomain>
      items={zones} limit={100} value={zone ?? null}
      itemToStringLabel={(z) => z.label}
      itemToStringValue={(z) => String(z.id)}
      isItemEqualToValue={(a, b) => a.id === b.id}
      onValueChange={(z) => z && select(z.id)}
    >
      <Combobox.TriggerValue aria-label="选择域名" placeholder="选择域名" className="dns-picker" title={zone?.label}>
        {zone && <span className="truncate-text">{zone.label}</span>}
      </Combobox.TriggerValue>
      <Combobox.Content className="dns-options">
        <Combobox.Input placeholder="搜索域名或账号" aria-label="搜索域名或账号" />
        <Combobox.Empty>没有匹配的域名</Combobox.Empty>
        <Combobox.List>
          {(z: DnsDomain) => <Combobox.Item key={z.id} value={z}>{z.label}</Combobox.Item>}
        </Combobox.List>
      </Combobox.Content>
    </Combobox>
  )
}

export function DnsRecords(props: Props) {
  const zone = props.zones.find((z) => z.id === props.selected)
  if (!zone) return (
    <ListPanel toolbar={
      <div className="dns-toolbar">
        {!!props.zones.length && <ZonePicker {...props} />}
        {props.hasAccounts && !props.zones.length && (
          <Link href="#dns/accounts" variant="current">管理服务商账号</Link>
        )}
        {!props.hasAccounts && (
          <Button icon={Plus} onClick={props.addAccount} disabled={props.blocked}>添加账号</Button>
        )}
      </div>
    }>
      <Empty
        className="panel-empty"
        size="sm" title={props.zones.length ? "请选择要管理的域名" : "暂无域名"}
        description={props.zones.length ? "可以按账号或域名搜索。" : props.hasAccounts
          ? "请在服务商账号中调整导入范围，或同步已有域名。" : "添加服务商账号并同步域名后，就可以管理解析记录。"}
      />
    </ListPanel>
  )
  return <RecordList key={[zone.id, zone.account.revision, zone.name].join("/")} {...props} zone={zone} />
}

function RecordValue({ record }: { record: DnsRecord }) {
  const [expanded, expand] = useState(false)
  const { value, name, type } = record
  if (value.length <= 140 && !value.includes("\n")) return <p className="body-text">{value}</p>
  const action = expanded ? "收起记录值" : "展开记录值"
  return (
    <>
      <p className={expanded ? "body-text" : "body-text dns-value-preview"}>{value}</p>
      <TextAction aria-label={`${action} ${name} ${type}`} aria-expanded={expanded} onClick={() => expand(!expanded)}>
        {action}
      </TextAction>
    </>
  )
}

function RecordList(props: Props & { zone: DnsDomain }) {
  const { zone, revision, reload, blocked } = props
  const [refresh, update] = useState(0)
  const { data: pageData, error, loading } = useRemote<DnsRecordPage>("dns/zones/" + zone.id + "/records", revision + refresh)
  const mismatch = !!pageData && (
    pageData.account_id !== zone.account.id || pageData.account_revision !== zone.account.revision ||
    pageData.zone_name !== zone.name || pageData.capabilities?.key !== zone.provider.key
  )
  const data = mismatch ? undefined : pageData
  const provider = data?.capabilities ?? zone.provider
  const { select } = props
  useEffect(() => {
    if (!mismatch) return
    select(undefined)
    reload()
    notify("账号或域名已变更", "请核对最新的域名列表，重新选择要管理的域名。")
  }, [mismatch, select, reload])
  const [search, find] = useState("")
  const [type, choose] = useState("all")
  const [current, turn] = useState(1)
  const [selection, setSelection] = useState<{ version: string; ids: Set<string> }>()
  const [editor, edit, visibility] = useDialogState<EditRecords>()
  const [problem, report] = useState("")
  const readOnly = provider.types.length === 0
  const disabled = blocked || loading || !!error || !data?.version || data.stale || !!data.error || readOnly
  const selected = selection?.version === data?.version && selection ? selection.ids : new Set<string>()
  const records = data?.records ?? []
  const types = useMemo(() => {
    const options = new Set(data?.records.map((r) => r.type))
    if (type !== "all") options.add(type)
    return Array.from(options).sort().map((value) => ({ value, label: value }))
  }, [data, type])
  const visible = records.filter((r) =>
    (type === "all" || r.type === type) && matches(search, r.name, r.value, r.remark),
  )
  const { rows, page } = slicePage(visible, current)
  const writable = (r: DnsRecord) => !r.readonly && provider.types.includes(r.type)
  const selectable = rows.filter(writable)
  const picked = records.filter((r) => selected.has(r.id))
  const pageCount = selectable.filter((r) => selected.has(r.id)).length
  const replaceable = ["A", "AAAA"].includes(picked[0]?.type) && picked.every((r) => r.type === picked[0].type)
  const lines = new Map(data?.lines.map((l) => [l.id, l.name]))
  const showStatus = provider.status || records.some((r) => !r.enabled)

  function reset() {
    turn(1)
    setSelection(undefined)
  }

  function check(items: DnsRecord[], value: boolean) {
    if (!data || disabled) return
    const ids = new Set(selected)
    for (const r of items) {
      if (value) ids.add(r.id)
      else ids.delete(r.id)
    }
    if (ids.size > changeLimit) return notify("一次最多选择 " + changeLimit + " 条记录")
    setSelection({ version: data.version, ids })
  }

  function open(mode: EditRecords["mode"], items: DnsRecord[]) {
    if (!data || disabled || !items.every(writable)) return
    edit({ mode, records: items, snapshot: data })
  }

  function done(result: DnsResult | string) {
    edit(undefined)
    setSelection(undefined)
    if (typeof result === "string") report(result)
    else {
      const message = resultLabels[result.status] + " · 已完成 " + result.completed + " / " + result.total
      if (result.status === "success" && result.completed === result.total) {
        notify("解析记录已更新", message)
        report("")
      } else {
        report(message + "。请先核对变更记录和服务商当前解析。\n" + result.error)
      }
    }
    reload()
  }

  return (
    <>
      <ListPanel toolbar={
        <div className="dns-record-tools">
          <div className="dns-toolbar dns-record-header">
            <ZonePicker {...props} />
            <span className="muted">{provider.name}{data && " · " + records.length + " 条记录"}</span>
            <span className="dns-spacer" />
            <Button icon={ArrowsClockwise} loading={loading} onClick={() => {
              setSelection(undefined)
              update((n) => n + 1)
            }}>刷新解析</Button>
            <Button icon={Plus} disabled={disabled} onClick={() => open("create", [])}>添加记录</Button>
          </div>
          <div className="dns-toolbar dns-record-filter">
            <ListSearch label="搜索主机记录或记录值" value={search} change={(s) => { find(s); reset() }} />
            <Select<string>
              aria-label="筛选记录类型" value={type}
              items={[{ value: "all", label: "全部类型" }, ...types]}
              onValueChange={(v) => { if (v) choose(v); reset() }}
            />
            <span className="dns-spacer" />
            {data && !data.stale && <span className="muted">上次读取 {timestamp(data.synced_at)}</span>}
          </div>
        </div>
      }>
        <Alert text={problem} />
        <Alert text={error || data?.error || ""} />
        {data && !data.stale && readOnly && <p className="muted" role="status">{provider.note}</p>}
        {data && (data.stale || error || data.error) && (
          <p className="muted" role="status">正在查看 {timestamp(data.synced_at)} 的快照。刷新成功后才能修改记录。</p>
        )}
        {loading && !data && <TableLoading kind="records" proxy={provider.proxy} showStatus={showStatus} label="正在读取解析记录" />}
        {picked.length > 0 && (
          <div className="dns-options-row inline-item wrap-items">
            <span>已选 {picked.length} / {changeLimit} 条</span>
            <Button size="sm" disabled={disabled || !replaceable} onClick={() => open("replace", picked)}>批量修改 IP</Button>
            <Button size="sm" disabled={disabled} onClick={() => open("delete", picked)}>批量删除</Button>
            <TextAction onClick={() => setSelection(undefined)}>取消选择</TextAction>
            {!replaceable && <span className="muted">批量修改 IP 需选择同一类型的 A 或 AAAA 记录。</span>}
          </div>
        )}
        {data && (!rows.length ? (
          <Empty className="panel-empty" size="sm" title={records.length ? "没有匹配的解析记录" : "暂无解析记录"} />
        ) : (
          <Table className="dns-table dns-records" layout="fixed">
            <TableHeader kind="records" proxy={provider.proxy} showStatus={showStatus} selection={
              <Checkbox
                aria-label="选择本页可编辑记录" disabled={disabled || !selectable.length}
                checked={!!pageCount && pageCount === selectable.length}
                indeterminate={pageCount > 0 && pageCount < selectable.length}
                onCheckedChange={(v) => check(selectable, v)}
              />
            } />
            <Table.Body>
              {rows.map((r) => (
                <Table.Row
                  key={r.id} className={disabled || !writable(r) ? undefined : "dns-clickable"}
                  onClick={disabled || !writable(r) ? undefined : onRowClick(() => open("update", [r]))}
                >
                  <Table.Cell data-row-control>
                    <Checkbox
                      aria-label={"选择 " + r.name + " " + r.type + " 记录"} checked={selected.has(r.id)}
                      disabled={disabled || !writable(r)}
                      onCheckedChange={(v) => check([r], v)}
                    />
                  </Table.Cell>
                  <Table.Cell>
                    {r.name}
                    {(r.line || lines.size > 0) && <p className="muted">{lines.get(r.line) ?? r.line}</p>}
                  </Table.Cell>
                  <Table.Cell>{r.type}</Table.Cell>
                  <Table.Cell>
                    <RecordValue record={r} />
                    {r.priority != null && <p className="muted">优先级 {r.priority}</p>}
                    {r.weight != null && <p className="muted">权重 {r.weight}</p>}
                    {r.remark && <p className="muted">{r.remark}</p>}
                  </Table.Cell>
                  <Table.Cell><span className="dns-small">TTL </span>{r.ttl || "自动"}</Table.Cell>
                  {provider.proxy && (
                    <Table.Cell>{r.proxied ? "已代理" : ["A", "AAAA", "CNAME"].includes(r.type) ? "仅 DNS" : "—"}</Table.Cell>
                  )}
                  {showStatus && <Table.Cell>{r.enabled ? "已启用" : "已停用"}</Table.Cell>}
                  <Table.Cell data-row-control>
                    {!writable(r) ? <span className="muted">只读</span> : (
                      <div className="dns-actions">
                        <TextAction aria-label={`编辑 ${r.name} ${r.type} 记录`} disabled={disabled} onClick={() => open("update", [r])}>
                          编辑
                        </TextAction>
                        <More label={r.name + " " + r.type + " 记录的更多操作"} disabled={disabled}>
                          <Menu.Item icon={Copy} onClick={() => open("copy", [r])}>复制为新记录</Menu.Item>
                          {provider.status && (
                            <Menu.Item icon={r.enabled ? Pause : Play} onClick={() => open("toggle", [r])}>
                              {r.enabled ? "停用记录" : "启用记录"}
                            </Menu.Item>
                          )}
                          <Menu.Separator />
                          <Menu.Item icon={Trash} variant="danger" onClick={() => open("delete", [r])}>删除记录</Menu.Item>
                        </More>
                      </div>
                    )}
                  </Table.Cell>
                </Table.Row>
              ))}
            </Table.Body>
          </Table>
        ))}
        <Pager page={page} total={visible.length} select={turn} unit="条解析记录" />
      </ListPanel>
      {editor && !mismatch && (
        <DnsRecordForm
          visibility={visibility}
          zone={{ ...zone, provider }} edit={editor} blocked={disabled || data?.version !== editor.snapshot.version}
          close={() => edit(undefined)} done={done} reload={reload}
        />
      )}
    </>
  )
}
