import { useEffect, useMemo, useRef, useState } from "react"
import { Button, DropdownMenu as Menu, Empty, LayerCard, Select, Table, Tabs } from "@cloudflare/kumo"
import { ArrowDown, ArrowsClockwise, ArrowsDownUp, ArrowUp, Bell, CalendarBlank, Gear, Globe, PencilSimple, Plus, Trash } from "@phosphor-icons/react"
import { api, reason, useRemote, type Channel } from "../api"
import { Alert, notify, timestamp } from "../components/Common"
import { DnsAccountForm, RemoveAccount, ZoneGroup } from "../components/DnsAccount"
import { DnsChanges } from "../components/DnsChanges"
import { DnsExpiry } from "../components/DnsExpiry"
import { More, Pager, Search, slicePage } from "../components/DnsControls"
import { DnsRecords } from "../components/DnsRecords"
import { PanelLoading } from "../components/Loading"
import { TextAction } from "../components/TextAction"
import {
  accountOptions, channelLabel, domains, matches, type DnsAccount, type DnsDomain, type DnsIndex,
} from "../dns"
import "../dns.css"

interface Props {
  channels: Channel[]
  revision: number
}

const tabs = [
  { value: "zones", label: "域名管理" },
  { value: "records", label: "解析记录" },
  { value: "accounts", label: "服务商账号" },
  { value: "changes", label: "变更记录" },
]

type Editor =
  | { action: "edit"; account?: DnsAccount }
  | { action: "remove"; account: DnsAccount }
  | { action: "group"; zone: DnsDomain }
  | { action: "expiry"; zones: DnsDomain[] }

const lastZoneKey = "gateway.dns.zone"

function lastZone() {
  try {
    return Number(localStorage.getItem(lastZoneKey)) || undefined
  } catch {
    return undefined
  }
}

export default function Dns({ channels, revision }: Props) {
  const [tab, setTab] = useState("zones")
  // A mismatched response requires explicit re-selection. A new account can auto-open its first zone.
  const [zone, setZone] = useState<number | null | undefined>(lastZone)
  function select(id?: number) {
    setZone(id ?? null)
    try {
      if (id) localStorage.setItem(lastZoneKey, String(id))
      else localStorage.removeItem(lastZoneKey)
    } catch {
      // Keep the in-memory selection if storage is unavailable.
    }
  }
  const [editor, edit] = useState<Editor>()
  const [refresh, update] = useState(0)
  const [syncing, setSyncing] = useState("")
  const [problem, setProblem] = useState("")
  const version = revision + refresh
  const { data, error, loading } = useRemote<DnsIndex>("dns", version)
  const zones = useMemo(() => data ? domains(data) : [], [data])
  const groups = useMemo(() => [...new Set(zones.map((z) => z.group).filter(Boolean))].sort(), [zones])
  useEffect(() => {
    if (tab !== "zones" || loading || !zones.some((z) => z.rdap_pending)) return
    const timer = window.setTimeout(() => update((n) => n + 1), zones.length > 1000 ? 8000 : 2000)
    return () => window.clearTimeout(timer)
  }, [tab, loading, zones])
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

  if (!data && loading) return <PanelLoading label="正在加载 DNS 管理" />
  if (!data) return <Alert text={error} />
  const directory = { index: data, zones, syncing, sync, edit, disabled: !!syncing || loading || !!error }
  const dialog = { close: () => edit(undefined), saved: save }
  return (
    <div className="dns-view">
      <Tabs
        variant="underline" value={tab} tabs={tabs}
        onValueChange={(next) => {
          // Reading records can establish a first snapshot and record count.
          if (tab === "records" && next === "zones") reload()
          if (next === "records" && !zones.some((z) => z.id === zone)) {
            if (zones.length) select(zones[0].id)
            else setZone(undefined)
          }
          setTab(next)
        }}
        aria-label="DNS 管理" className="dns-tabs" listClassName="dns-tabs-list"
        labels={{ scrollStart: "向左滚动", scrollEnd: "向右滚动" }}
      />
      <Alert text={error || problem} />
      <LayerCard className="dns-panel">
        <LayerCard.Primary className="dns-body">
          <Zones
            {...directory} hidden={tab !== "zones"} groups={groups} reload={reload}
            open={(id) => {
              select(id)
              setTab("records")
            }}
          />
          <Accounts {...directory} hidden={tab !== "accounts"} channels={channels} />
          {tab === "records" && (
            <DnsRecords
              zones={zones} selected={zone === undefined ? zones[0]?.id : zone ?? undefined} select={select} revision={version} reload={reload}
              blocked={directory.disabled} addAccount={() => edit({ action: "edit" })}
              hasAccounts={!!data.accounts.length} manageAccounts={() => setTab("accounts")}
            />
          )}
          {tab === "changes" && <DnsChanges index={data} revision={version} />}
        </LayerCard.Primary>
      </LayerCard>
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
  syncing: string
  disabled: boolean
  sync: (accounts: DnsAccount[]) => void
  edit: (editor: Editor) => void
  hidden: boolean
}

function Actions({ accounts, syncing, sync, edit, disabled }: Omit<Directory, "index" | "zones" | "hidden"> & {
  accounts: DnsAccount[]
}) {
  return (
    <>
      <Button
        icon={ArrowsClockwise} onClick={() => sync(accounts)} loading={!!syncing}
        disabled={disabled || !accounts.length} title={"同步 " + accounts.length + " 个账号的域名"}
      >
        {syncing || "同步域名"}
      </Button>
      <Button variant="primary" icon={Plus} onClick={() => edit({ action: "edit" })} disabled={disabled}>
        添加账号
      </Button>
    </>
  )
}

function BatchRegistration({ zones, disabled, reload }: { zones: DnsDomain[]; disabled: boolean; reload: () => void }) {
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
    <Button
      className="dns-batch-registration" icon={CalendarBlank} onClick={query} loading={busy}
      disabled={disabled || busy || !ready.length || running}
      title={running ? "正在后台查询，剩余 " + pending + " 个域名"
        : "查询筛选范围内 " + ready.length + " 个域名的注册和到期时间，跳过已排队和手动填写的域名"}
    >
      {running ? "批量查询中…" : "批量查询时间"}
    </Button>
  )
}

function ZoneDates({ zone, disabled, reload }: { zone: DnsDomain; disabled: boolean; reload: () => void }) {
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
  const action = checking || zone.rdap_pending ? "查询中…" : zone.rdap_error ? "查询失败 · 重试" : zone.checked_at ? "未公开 · 重查" : "查询时间"
  return (
    <>
      <Table.Cell>
        <span className="dns-small">注册 </span>
        {zone.registered_at ? <time title={timestamp(zone.registered_at)}>{timestamp(zone.registered_at).slice(0, 10)}</time> : "—"}
      </Table.Cell>
      <Table.Cell>
        {zone.expires_at ? (
          <>
            <span className="dns-small">到期 </span>
            <time title={timestamp(zone.expires_at)}>{timestamp(zone.expires_at).slice(0, 10)}</time>
            {zone.manual_dates && <p className="muted">手动填写</p>}
            {zone.rdap_pending && <p className="muted">更新中…</p>}
            {zone.rdap_error && <p className="dns-error" title={zone.rdap_error}>更新失败</p>}
            {days != null && days <= 30 && <p className="dns-error">{days <= 0 ? "已到期" : days + " 天内到期"}</p>}
            {zone.expiry_notify && <p className="muted">{zone.account.notify ? "已开启提醒" : "提醒已暂停"}</p>}
          </>
        ) : (
          <TextAction type="button" title={zone.rdap_error || undefined} aria-label={action + " " + zone.label}
            disabled={disabled || checking || zone.rdap_pending} onClick={lookup}>
            {action}
          </TextAction>
        )}
      </Table.Cell>
    </>
  )
}

function Zones(props: Directory & { groups: string[]; open: (id: number) => void; reload: () => void }) {
  const { index, zones, hidden, open, edit, disabled, groups } = props
  const [search, find] = useState("")
  const [account, choose] = useState("all")
  const [group, filter] = useState("all")
  const [sort, order] = useState<"none" | "ascending" | "descending">("none")
  const [current, turn] = useState(1)
  if (hidden) return null
  const accountId = index.accounts.some((a) => String(a.id) === account) ? account : "all"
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
  const SortIcon = sort === "ascending" ? ArrowUp : sort === "descending" ? ArrowDown : ArrowsDownUp
  const sortButton = (
    <Button variant="ghost" size="sm"
      type="button" className="dns-expiry-sort" data-direction={sort}
      aria-label={sort === "none" ? "按到期时间升序排列" : sort === "ascending" ? "按到期时间降序排列" : "恢复默认排序"}
      onClick={() => {
        order(sort === "none" ? "ascending" : sort === "ascending" ? "descending" : "none")
        turn(1)
      }}
    >
      到期时间 <SortIcon size={15} aria-hidden />
    </Button>
  )
  const { rows, page } = slicePage(filtered, current)
  const pending = filtered.filter((z) => z.rdap_pending).length
  const accounts = index.accounts.filter((a) => accountId === "all" || String(a.id) === accountId)
  return (
    <>
      <div className="dns-toolbar dns-zone-toolbar">
        <div className="dns-zone-search">
          <Search label="搜索域名或备注" value={search} change={(s) => { find(s); turn(1) }} />
          {sortButton}
        </div>
        <Select<string>
          aria-label="筛选账号" value={accountId} items={accountOptions(index.accounts)}
          onValueChange={(v) => { if (v) choose(v); turn(1) }}
        />
        <Select<string>
          aria-label="筛选分组" value={groupKey}
          items={[
            { value: "all", label: "全部分组" },
            { value: "none", label: "未分组" },
            ...groups.map((g) => ({ value: "g:" + g, label: g })),
          ]}
          onValueChange={(v) => { if (v != null) filter(v); turn(1) }}
        />
        <span className="dns-spacer" />
        <BatchRegistration zones={filtered} disabled={disabled} reload={props.reload} />
        <Button icon={Bell} disabled={disabled || !filtered.length}
          onClick={() => edit({ action: "expiry", zones: filtered })}>
          批量提醒
        </Button>
        <Actions {...props} accounts={accounts} />
      </div>
      {pending > 0 && (
        <p role="status" className="muted">
          正在查询注册和到期时间，剩余 {pending} 个域名。离开页面后会继续查询。
        </p>
      )}
      {!rows.length ? (
        <Empty
          icon={<Globe size={28} />} size="sm"
          title={zones.length ? "没有匹配的域名" : "暂无域名"}
          description={zones.length ? "请调整搜索词或筛选条件。" : index.accounts.length
            ? "请同步域名，或在服务商账号中检查访问权限。"
            : "添加 DNS 服务商账号后，在这里管理域名和解析记录。"}
        />
      ) : (
        <Table className="dns-table dns-zones">
          <Table.Header>
            <Table.Row>
              {["域名", "服务商", "账号", "分组", "注册时间"].map((h) => <Table.Head key={h}>{h}</Table.Head>)}
              <Table.Head aria-sort={sort}>{sortButton}</Table.Head>
              <Table.Head>记录数</Table.Head>
              <Table.Head>操作</Table.Head>
            </Table.Row>
          </Table.Header>
          <Table.Body>
            {rows.map((z) => (
              <Table.Row key={z.id}>
                <Table.Cell>
                  <TextAction aria-label={z.label} onClick={() => open(z.id)}>{z.display}</TextAction>
                  {z.remark && <p className="muted dns-zone-remark">{z.remark}</p>}
                </Table.Cell>
                <Table.Cell>{z.provider.name}</Table.Cell>
                <Table.Cell>
                  {z.account.name}
                  {z.account.error && <span className="dns-error" title={z.account.error}> · 同步异常</span>}
                </Table.Cell>
                <Table.Cell>{z.group || "未分组"}</Table.Cell>
                <ZoneDates zone={z} disabled={disabled} reload={props.reload} />
                <Table.Cell aria-label={"记录数 " + (z.count ?? "未知")}>{z.count ?? "—"}</Table.Cell>
                <Table.Cell>
                  <div className="dns-actions">
                    <TextAction aria-label={"管理解析 " + z.label} onClick={() => open(z.id)}>管理解析</TextAction>
                    <More label={z.label + " 的更多操作"} disabled={disabled}>
                      <Menu.Item icon={Gear} onClick={() => edit({ action: "group", zone: z })}>域名设置</Menu.Item>
                      <Menu.Item icon={PencilSimple} onClick={() => edit({ action: "edit", account: z.account })}>编辑账号</Menu.Item>
                    </More>
                  </div>
                </Table.Cell>
              </Table.Row>
            ))}
          </Table.Body>
        </Table>
      )}
      <Pager page={page} total={filtered.length} select={turn} unit="个域名" />
    </>
  )
}

function Accounts(props: Directory & { channels: Channel[] }) {
  const { index, zones, hidden, channels, disabled, edit, sync } = props
  const [search, find] = useState("")
  const [provider, choose] = useState("all")
  const [current, turn] = useState(1)
  if (hidden) return null
  const filtered = index.accounts.filter((a) => (provider === "all" || provider === a.provider) && matches(search, a.name))
  const { rows, page } = slicePage(filtered, current)
  const counts = new Map<number, number>()
  for (const z of zones) counts.set(z.account_id, (counts.get(z.account_id) ?? 0) + 1)
  return (
    <>
      <div className="dns-toolbar">
        <Search label="搜索账号" value={search} change={(s) => { find(s); turn(1) }} />
        <Select<string>
          aria-label="筛选服务商" value={provider}
          items={[{ value: "all", label: "全部服务商" }, ...index.providers.map((p) => ({ value: p.key, label: p.name }))]}
          onValueChange={(v) => { if (v) choose(v); turn(1) }}
        />
        <span className="dns-spacer" />
        <Actions {...props} accounts={filtered} />
      </div>
      {!rows.length ? (
        <Empty size="sm" title={index.accounts.length ? "没有匹配的账号" : "暂无服务商账号"} />
      ) : (
        <Table className="dns-table dns-accounts">
          <Table.Header>
            <Table.Row>
              {["账号", "服务商", "域名数", "通知", "上次同步", "操作"].map((h) => <Table.Head key={h}>{h}</Table.Head>)}
            </Table.Row>
          </Table.Header>
          <Table.Body>
            {rows.map((a) => (
              <Table.Row key={a.id}>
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
    </>
  )
}
