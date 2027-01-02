import { useEffect, useMemo, useRef, useState } from "react"
import { Button, DropdownMenu as Menu, Empty, LayerCard, Select, Table, Tabs } from "@cloudflare/kumo"
import { ArrowsClockwise, FolderOpen, Globe, PencilSimple, Plus, Trash } from "@phosphor-icons/react"
import { api, reason, useRemote, type Channel } from "../api"
import { Alert, notify, timestamp } from "../components/Common"
import { DnsAccountForm, RemoveAccount, ZoneGroup } from "../components/DnsAccount"
import { DnsChanges } from "../components/DnsChanges"
import { More, Pager, Search, slicePage } from "../components/DnsControls"
import { DnsRecords } from "../components/DnsRecords"
import { PanelLoading } from "../components/Loading"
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

export default function Dns({ channels, revision }: Props) {
  const [tab, setTab] = useState("zones")
  const [zone, select] = useState<number>()
  const [editor, edit] = useState<Editor>()
  const [refresh, update] = useState(0)
  const [syncing, setSyncing] = useState("")
  const [problem, setProblem] = useState("")
  const version = revision + refresh
  const { data, error, loading } = useRemote<DnsIndex>("dns", version)
  const zones = useMemo(() => data ? domains(data) : [], [data])
  const groups = useMemo(() => [...new Set(zones.map((z) => z.group).filter(Boolean))].sort(), [zones])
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
          setTab(next)
        }}
        aria-label="DNS 管理" className="dns-tabs" listClassName="dns-tabs-list"
        labels={{ scrollStart: "向左滚动", scrollEnd: "向右滚动" }}
      />
      <Alert text={error || problem} />
      <LayerCard className="dns-panel">
        <LayerCard.Primary className="dns-body">
          <Zones
            {...directory} hidden={tab !== "zones"} groups={groups}
            open={(id) => {
              select(id)
              setTab("records")
            }}
          />
          <Accounts {...directory} hidden={tab !== "accounts"} channels={channels} />
          {tab === "records" && (
            <DnsRecords
              zones={zones} selected={zone} select={select} revision={version} reload={reload}
              blocked={directory.disabled} addAccount={() => edit({ action: "edit" })}
              hasAccounts={!!data.accounts.length}
            />
          )}
          {tab === "changes" && <DnsChanges index={data} revision={version} />}
        </LayerCard.Primary>
      </LayerCard>
      {editor?.action === "edit" && (
        <DnsAccountForm {...dialog} account={editor.account} channels={channels} index={data} />
      )}
      {editor?.action === "remove" && <RemoveAccount {...dialog} account={editor.account} />}
      {editor?.action === "group" && (
        <ZoneGroup {...dialog} zone={editor.zone} account={editor.zone.account.name} groups={groups} />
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

function Zones(props: Directory & { groups: string[]; open: (id: number) => void }) {
  const { index, zones, hidden, open, edit, disabled, groups } = props
  const [search, find] = useState("")
  const [account, choose] = useState("all")
  const [group, filter] = useState("all")
  const [current, turn] = useState(1)
  if (hidden) return null
  const accountId = index.accounts.some((a) => String(a.id) === account) ? account : "all"
  const groupKey = group === "none" || group.startsWith("g:") && groups.includes(group.slice(2)) ? group : "all"
  const filtered = zones.filter((z) =>
    (accountId === "all" || z.account.id === Number(accountId)) &&
    (groupKey === "all" || z.group === (groupKey === "none" ? "" : groupKey.slice(2))) &&
    matches(search, z.name),
  )
  const { rows, page } = slicePage(filtered, current)
  const accounts = index.accounts.filter((a) => accountId === "all" || String(a.id) === accountId)
  return (
    <>
      <div className="dns-toolbar">
        <Search label="搜索域名" value={search} change={(s) => { find(s); turn(1) }} />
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
        <Actions {...props} accounts={accounts} />
      </div>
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
              {["域名", "服务商", "账号", "分组", "记录数", "操作"].map((h) => <Table.Head key={h}>{h}</Table.Head>)}
            </Table.Row>
          </Table.Header>
          <Table.Body>
            {rows.map((z) => (
              <Table.Row key={z.id}>
                <Table.Cell>{z.display}</Table.Cell>
                <Table.Cell>{z.provider.name}</Table.Cell>
                <Table.Cell>
                  {z.account.name}
                  {z.account.error && <span className="dns-error" title={z.account.error}> · 同步异常</span>}
                </Table.Cell>
                <Table.Cell>{z.group || "未分组"}</Table.Cell>
                <Table.Cell aria-label={"记录数 " + (z.count ?? "未知")}>{z.count ?? "—"}</Table.Cell>
                <Table.Cell>
                  <div className="dns-actions">
                    <button className="text-action" onClick={() => open(z.id)}>管理解析</button>
                    <More label={z.label + " 的更多操作"} disabled={disabled}>
                      <Menu.Item icon={FolderOpen} onClick={() => edit({ action: "group", zone: z })}>设置分组</Menu.Item>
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
                <Table.Cell aria-label={"域名数 " + (counts.get(a.id) ?? 0)}>{counts.get(a.id) ?? 0}</Table.Cell>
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
                    <button className="text-action" disabled={disabled} onClick={() => edit({ action: "edit", account: a })}>编辑</button>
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
