import { useEffect, useMemo, useRef, useState } from "react"
import { Button, DropdownMenu as Menu, Empty, Select, Table } from "@cloudflare/kumo"
import { ArrowLeft, ArrowsClockwise, Bell, CalendarBlank, CaretDown, CaretRight, Gear, Globe, PencilSimple, Trash } from "@phosphor-icons/react"
import { api, reason, useRemote, type Channel } from "../api"
import { useDialogState } from "../hooks/useDialogState"
import { Alert, notify, timestamp } from "../components/Common"
import { DnsAccountForm, RemoveAccount, ZoneGroup } from "../components/DnsAccount"
import { DnsChanges } from "../components/DnsChanges"
import { DnsExpiry } from "../components/DnsExpiry"
import { ListPanel, ListSearch } from "../components/ListControls"
import { More, onRowClick, Pager, slicePage } from "../components/DnsControls"
import { DnsRecords } from "../components/DnsRecords"
import { TableHeader } from "../components/TableHeader"
import { PageLoading } from "../components/PageLoading"
import { PageActions } from "../components/PageHeader"
import { DirectoryButtons, ExpirySort } from "../components/PageControls"
import { TextAction } from "../components/TextAction"
import {
  accountOptions, channelLabel, domains, matches, type DnsAccount, type DnsDomain, type DnsIndex,
} from "../dns"
import "../dns.css"

interface Props {
  section: "#dns" | "#dns/accounts" | "#dns/changes"
  channels: Channel[]
  revision: number
}

type Editor =
  | { action: "edit"; account?: DnsAccount }
  | { action: "remove"; account: DnsAccount }
  | { action: "group"; zone: DnsDomain }
  | { action: "expiry"; zones: DnsDomain[] }

export default function Dns({ section, channels, revision }: Props) {
  // A null selection keeps the picker open after an account or domain mismatch.
  const [zone, setZone] = useState<number | null>()
  const records = section === "#dns" && zone !== undefined
  const directoryPage = section === "#dns" && !records
  const [zoneAccount, selectAccount] = useState("all")
  const [accountSearch, searchAccounts] = useState("")
  const [provider, selectProvider] = useState("all")
  const [editor, edit, visibility] = useDialogState<Editor>()
  const [refresh, update] = useState(0)
  const [syncing, setSyncing] = useState("")
  const [problem, setProblem] = useState("")
  const version = revision + refresh
  const { data, error, loading } = useRemote<DnsIndex>("dns", version)
  const zones = useMemo(() => data ? domains(data) : [], [data])
  const groups = useMemo(() => [...new Set(zones.map((z) => z.group).filter(Boolean))].sort(), [zones])
  useEffect(() => {
    if (!directoryPage || loading || !zones.some((z) => z.rdap_pending)) return
    const timer = window.setTimeout(() => update((n) => n + 1), zones.length > 1000 ? 8000 : 2000)
    return () => window.clearTimeout(timer)
  }, [directoryPage, loading, zones])
  const stopped = useRef(false)
  useEffect(() => {
    stopped.current = false
    return () => { stopped.current = true }
  }, [])

  function reload() {
    update((n) => n + 1)
  }

  function save() {
    edit(undefined)
    setProblem("")
    reload()
  }

  async function sync(accounts: DnsAccount[]) {
    if (syncing || !accounts.length) return
    setProblem("")
    const errors: string[] = []
    let total = 0
    for (const [i, account] of accounts.entries()) {
      if (stopped.current) return
      setSyncing("同步中 " + (i + 1) + "/" + accounts.length)
      try {
        const result = await api<{ count: number }>("dns/accounts/" + account.id + "/sync", "POST")
        total += result.count
      } catch (e) {
        errors.push(account.name + " · " + reason(e))
      }
    }
    if (stopped.current) return
    setSyncing("")
    setProblem(errors.join("\n"))
    if (errors.length < accounts.length) notify("已同步 " + total + " 个域名", "成功同步 " + (accounts.length - errors.length) + " 个账号。")
    reload()
  }

  const disabled = !!syncing || loading || !!error
  // The page action must sync the same accounts as the active directory.
  const accounts = data?.accounts ?? []
  const accountId = accounts.some((a) => String(a.id) === zoneAccount) ? zoneAccount : "all"
  const filteredAccounts = accounts.filter((a) =>
    (provider === "all" || provider === a.provider) && matches(accountSearch, a.name),
  )
  const syncTargets = section === "#dns/accounts" ? filteredAccounts
    : accounts.filter((a) => accountId === "all" || String(a.id) === accountId)
  const header = (
    <PageActions>
      {records && (
        <Button icon={ArrowLeft} onClick={() => {
          setZone(undefined)
          // A first read can establish the record count for this domain.
          reload()
        }}>返回域名列表</Button>
      )}
      {error ? (
        <Button onClick={reload} loading={loading}>重新加载</Button>
      ) : (directoryPage || section === "#dns/accounts") && (
        <DirectoryButtons
          add={data && !disabled ? () => edit({ action: "edit" }) : undefined}
          sync={disabled ? undefined : () => sync(syncTargets)}
          syncing={syncing}
          hasAccounts={accounts.length > 0}
          count={syncTargets.length}
        />
      )}
    </PageActions>
  )
  if (!data && loading) return <PageLoading section={section} label="正在加载 DNS 管理" />
  if (!data) return (
    <div className="dns-view">
      {header}
      <Alert text={error} />
    </div>
  )
  const directory = { index: data, zones, edit, disabled }
  const dialog = { visibility, close: () => edit(undefined), saved: save }
  return (
    <div className="dns-view">
      {header}
      <Alert text={error || problem} />
      {section === "#dns" && (
        <Zones
          {...directory} hidden={records} groups={groups} reload={reload}
          accountId={accountId} choose={selectAccount} open={(id) => {
            setZone(id)
            window.scrollTo(0, 0)
          }}
        />
      )}
      {section === "#dns/accounts" && (
        <Accounts
          {...directory} channels={channels} sync={sync}
          filtered={filteredAccounts} search={accountSearch} find={searchAccounts}
          provider={provider} choose={selectProvider}
        />
      )}
      {records && (
        <DnsRecords
          zones={zones} selected={zone ?? undefined} select={(id) => setZone(id ?? null)}
          revision={version} reload={reload} blocked={disabled} addAccount={() => edit({ action: "edit" })}
          hasAccounts={!!accounts.length}
        />
      )}
      {section === "#dns/changes" && <DnsChanges index={data} revision={version} />}
      {editor?.action === "edit" && (
        <DnsAccountForm {...dialog} account={editor.account} channels={channels} index={data} />
      )}
      {editor?.action === "remove" && <RemoveAccount {...dialog} account={editor.account} />}
      {editor?.action === "expiry" && <DnsExpiry {...dialog} zones={editor.zones} />}
      {editor?.action === "group" && (
        <ZoneGroup
          {...dialog} zone={zones.find((z) => z.id === editor.zone.id && z.revision === editor.zone.revision) ?? editor.zone}
          account={editor.zone.account.name} groups={groups}
          notifications={editor.zone.account.notify} refreshed={reload}
        />
      )}
    </div>
  )
}

interface Directory {
  index: DnsIndex
  zones: DnsDomain[]
  disabled: boolean
  edit: (editor: Editor) => void
}

function BatchActions({ zones, disabled, reload, remind }: {
  zones: DnsDomain[]
  disabled: boolean
  reload: () => void
  remind: () => void
}) {
  const [busy, setBusy] = useState(false)
  const [submitted, setSubmitted] = useState<Set<number>>()
  const eligible = zones.filter((z) => !z.manual_dates)
  const ready = eligible.filter((z) => !z.rdap_pending)
  const pending = eligible.length - ready.length
  const running = pending > 0 && ready.every((z) => submitted?.has(z.id))
  const skipped = zones.length - eligible.length
  useEffect(() => {
    if (!pending) setSubmitted(undefined)
  }, [pending])

  async function query() {
    if (busy || running || !ready.length) return
    setBusy(true)
    let queued = 0
    try {
      for (let i = 0; i < ready.length; i += 50000) {
        const ids = ready.slice(i, i + 50000).map((z) => z.id)
        const result = await api<{ queued: number }>("dns/zones/registration", "POST", { ids })
        queued += result.queued
      }
      setSubmitted(new Set(eligible.map((z) => z.id)))
      notify(queued ? "已安排查询 " + queued + " 个域名" : "没有新增查询",
        "后台将查询注册和到期时间。" + (skipped ? "已跳过 " + skipped + " 个手动填写的域名。" : ""))
    } catch (e) {
      notify("批量查询未全部提交", reason(e))
    } finally {
      setBusy(false)
      reload()
    }
  }
  return (
    <Menu>
      <Menu.Trigger render={<Button disabled={disabled || busy || !zones.length} loading={busy} />}>
        批量操作<CaretDown size={14} aria-hidden />
      </Menu.Trigger>
      <Menu.Content align="end">
        <Menu.Group>
          <Menu.Label>已筛选 {zones.length} 个域名</Menu.Label>
          <Menu.Item
            icon={CalendarBlank} onClick={query} disabled={disabled || busy || !ready.length || running}
            title={running ? "正在后台查询，剩余 " + pending + " 个域名"
              : "查询筛选范围内 " + ready.length + " 个域名的注册和到期时间，跳过已排队和手动填写的域名"}
          >
            {running ? "批量查询中…" : "批量查询时间"}
          </Menu.Item>
          <Menu.Item icon={Bell} onClick={remind}>批量提醒</Menu.Item>
        </Menu.Group>
      </Menu.Content>
    </Menu>
  )
}

function ZoneExpiry({ zone, disabled, reload }: { zone: DnsDomain; disabled: boolean; reload: () => void }) {
  const [checking, setChecking] = useState(false)
  async function lookup() {
    setChecking(true)
    try {
      await api("dns/zones/" + zone.id + "/registration", "POST")
      reload()
    } catch (e) {
      notify(zone.name + " 查询失败", reason(e) + "。也可在「域名设置」中手动填写。")
    } finally {
      setChecking(false)
    }
  }
  const days = zone.expires_at ? Math.ceil((zone.expires_at * 1000 - Date.now()) / 86_400_000) : undefined
  const expiryClass = days != null && days <= 30 ? (days <= 0 ? "dns-error" : "dns-warning") : undefined
  const action = checking || zone.rdap_pending ? "查询中…" : zone.rdap_error ? "查询失败 · 重试" : zone.checked_at ? "未公开 · 重查" : "查询时间"
  return (
    <Table.Cell className={expiryClass}>
      {zone.expires_at ? (
        <>
          <span className="dns-small">到期 </span>
          <time title={timestamp(zone.expires_at)}>{timestamp(zone.expires_at).slice(0, 10)}</time>
          {zone.manual_dates && <p className="muted">手动填写</p>}
          {zone.rdap_pending && <p className="muted">更新中…</p>}
          {zone.rdap_error && <p className="dns-error" title={zone.rdap_error}>更新失败</p>}
          {days != null && days <= 30 && <p>{days <= 0 ? "已到期" : days + " 天内到期"}</p>}
          {zone.expiry_notify && <p className="muted">{zone.account.notify ? "已开启提醒" : "提醒已暂停"}</p>}
        </>
      ) : (
        <TextAction type="button" title={zone.rdap_error || undefined} aria-label={action + " " + zone.label}
          disabled={disabled || checking || zone.rdap_pending} onClick={lookup}>
          {action}
        </TextAction>
      )}
    </Table.Cell>
  )
}

interface ZoneListProps extends Directory {
  hidden: boolean
  accountId: string
  choose: (id: string) => void
  groups: string[]
  open: (id: number) => void
  reload: () => void
}

function Zones(props: ZoneListProps) {
  const { index, zones, hidden, open, edit, disabled, groups, accountId, choose } = props
  const [search, find] = useState("")
  const [advanced, expand] = useState(false)
  const [group, filter] = useState("all")
  const [sort, order] = useState<"none" | "ascending" | "descending">("none")
  const [current, turn] = useState(1)
  if (hidden) return null
  if (!zones.length) return (
    <ListPanel>
      <Empty
        className="panel-empty"
        icon={<Globe size={28} />} size="sm" title="暂无域名"
        description={index.accounts.length ? "请同步域名，或在服务商账号中检查访问权限。" : "添加 DNS 服务商账号后，即可管理域名和解析记录。"}
      />
    </ListPanel>
  )
  const groupKey = group === "none" || group.startsWith("g:") && groups.includes(group.slice(2)) ? group : "all"
  const filtered = zones.filter((z) =>
    (accountId === "all" || z.account.id === Number(accountId)) &&
    (groupKey === "all" || z.group === (groupKey === "none" ? "" : groupKey.slice(2))) &&
    matches(search, z.name, z.remark ?? ""),
  )
  if (sort !== "none") {
    filtered.sort((a, b) => {
      if (a.expires_at == null) return b.expires_at == null ? 0 : 1
      if (b.expires_at == null) return -1
      return sort === "ascending" ? a.expires_at - b.expires_at : b.expires_at - a.expires_at
    })
  }
  const sortButton = (
    <ExpirySort sort={sort} toggle={() => {
      order(sort === "none" ? "ascending" : sort === "ascending" ? "descending" : "none")
      turn(1)
    }} />
  )
  const { rows, page } = slicePage(filtered, current)
  const pending = filtered.filter((z) => z.rdap_pending).length
  return (
    <ListPanel toolbar={
      <div className="dns-toolbar dns-zone-toolbar">
        <ListSearch
          label="搜索域名或备注" value={search} change={(s) => { find(s); turn(1) }}
          filters={{ label: "搜索和筛选域名", count: groupKey === "all" ? 0 : 1, open: advanced, toggle: () => expand(!advanced) }}
        />
        <Select<string>
          aria-label="筛选账号" value={accountId} items={accountOptions(index.accounts)}
          onValueChange={(v) => { if (v) choose(v); turn(1) }}
        />
        <span className="dns-spacer" />
        <BatchActions
          zones={filtered} disabled={disabled} reload={props.reload}
          remind={() => edit({ action: "expiry", zones: filtered })}
        />
        {sortButton}
      </div>
    }>
      {advanced && (
        <div className="dns-toolbar dns-options-row">
          <Select<string>
            aria-label="筛选分组" value={groupKey}
            items={[
              { value: "all", label: "全部分组" },
              { value: "none", label: "未分组" },
              ...groups.map((g) => ({ value: "g:" + g, label: g })),
            ]}
            onValueChange={(v) => { if (v != null) filter(v); turn(1) }}
          />
          <TextAction onClick={() => { filter("all"); choose("all"); find(""); turn(1) }}>重置筛选</TextAction>
        </div>
      )}
      {pending > 0 && (
        <p role="status" className="muted">
          正在查询注册和到期时间，剩余 {pending} 个域名。离开页面后会继续查询。
        </p>
      )}
      {!rows.length ? (
        <Empty
          className="panel-empty"
          icon={<Globe size={28} />} size="sm"
          title="没有匹配的域名"
          description="请调整搜索词或筛选条件。"
        />
      ) : (
        <Table className="dns-table dns-zones dns-clickable" layout="fixed">
          <TableHeader kind="zones" sort={sort} sortButton={sortButton} />
          <Table.Body>
            {rows.map((z) => (
              <Table.Row key={z.id} onClick={onRowClick(() => open(z.id))}>
                <Table.Cell>
                  <Button variant="ghost" className="dns-name" aria-label={z.label} onClick={() => open(z.id)}>
                    {z.display}
                  </Button>
                  {z.remark && <p className="muted dns-zone-remark">{z.remark}</p>}
                </Table.Cell>
                <Table.Cell>
                  {z.provider.name}
                  <p className="muted">{z.account.name}</p>
                  {z.account.error && <span className="dns-error" title={z.account.error}> · 同步异常</span>}
                </Table.Cell>
                <Table.Cell>{z.group || "未分组"}</Table.Cell>
                <ZoneExpiry zone={z} disabled={disabled} reload={props.reload} />
                <Table.Cell className="dns-zone-count" aria-label={"记录数 " + (z.count ?? "未知")}>{z.count ?? "—"}</Table.Cell>
                <Table.Cell>
                  <div className="dns-actions">
                    <More label={z.label + " 的更多操作"} disabled={disabled}>
                      <Menu.Item icon={Gear} onClick={() => edit({ action: "group", zone: z })}>域名设置</Menu.Item>
                      <Menu.Item icon={PencilSimple} onClick={() => edit({ action: "edit", account: z.account })}>编辑账号</Menu.Item>
                    </More>
                    <Button variant="ghost" size="sm" shape="square" aria-label={"管理解析 " + z.label} onClick={() => open(z.id)}>
                      <CaretRight size={16} aria-hidden />
                    </Button>
                  </div>
                </Table.Cell>
              </Table.Row>
            ))}
          </Table.Body>
        </Table>
      )}
      <Pager page={page} total={filtered.length} select={turn} unit="个域名" />
    </ListPanel>
  )
}

interface AccountListProps extends Directory {
  channels: Channel[]
  filtered: DnsAccount[]
  search: string
  find: (value: string) => void
  provider: string
  choose: (value: string) => void
  sync: (accounts: DnsAccount[]) => void
}

function Accounts(props: AccountListProps) {
  const { index, zones, channels, disabled, edit, sync, filtered, search, find, provider, choose } = props
  const [current, turn] = useState(1)
  if (!index.accounts.length) return (
    <ListPanel>
      <Empty className="panel-empty" size="sm" title="暂无服务商账号" description="添加账号后，可以同步域名并设置通知。" />
    </ListPanel>
  )
  const { rows, page } = slicePage(filtered, current)
  const counts = new Map<number, number>()
  for (const z of zones) counts.set(z.account_id, (counts.get(z.account_id) ?? 0) + 1)
  return (
    <ListPanel toolbar={
      <div className="dns-toolbar dns-account-toolbar">
        <ListSearch label="搜索账号" value={search} change={(s) => { find(s); turn(1) }} />
        <Select<string>
          aria-label="筛选服务商" value={provider}
          items={[{ value: "all", label: "全部服务商" }, ...index.providers.map((p) => ({ value: p.key, label: p.name }))]}
          onValueChange={(v) => { if (v) choose(v); turn(1) }}
        />
      </div>
    }>
      {!rows.length ? (
        <Empty className="panel-empty" size="sm" title="没有匹配的账号" />
      ) : (
        <Table className="dns-table dns-accounts" layout="fixed">
          <TableHeader kind="accounts" />
          <Table.Body>
            {rows.map((a) => (
              <Table.Row
                key={a.id} className={disabled ? undefined : "dns-clickable"}
                onClick={disabled ? undefined : onRowClick(() => edit({ action: "edit", account: a }))}
              >
                <Table.Cell>{a.name}</Table.Cell>
                <Table.Cell>{index.providers.find((p) => p.key === a.provider)?.name ?? a.provider}</Table.Cell>
                <Table.Cell aria-label={"域名数 " + (counts.get(a.id) ?? 0)}>
                  {counts.get(a.id) ?? 0}<span className="dns-small"> 个域名</span>
                  {a.selection && <span className="muted"> · 仅选定</span>}
                </Table.Cell>
                <Table.Cell>
                  {channelLabel(a, channels)}
                  {a.watch && <p className="muted">已开启外部检查</p>}
                </Table.Cell>
                <Table.Cell>
                  {a.synced_at ? <time>{timestamp(a.synced_at)}</time> : "尚未同步"}
                  {a.error && <p className="dns-error">{a.error}</p>}
                </Table.Cell>
                <Table.Cell>
                  <div className="dns-actions">
                    <TextAction aria-label={"编辑账号 " + a.name} disabled={disabled} onClick={() => edit({ action: "edit", account: a })}>
                      编辑
                    </TextAction>
                    <More label={a.name + " 的更多操作"} disabled={disabled}>
                      <Menu.Item icon={ArrowsClockwise} onClick={() => sync([a])}>同步此账号</Menu.Item>
                      <Menu.Separator />
                      <Menu.Item variant="danger" icon={Trash} onClick={() => edit({ action: "remove", account: a })}>移除账号</Menu.Item>
                    </More>
                  </div>
                </Table.Cell>
              </Table.Row>
            ))}
          </Table.Body>
        </Table>
      )}
      <Pager page={page} total={filtered.length} select={turn} unit="个账号" />
    </ListPanel>
  )
}
