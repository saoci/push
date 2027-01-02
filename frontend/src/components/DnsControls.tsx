import type { ReactNode } from "react"
import { Button, DropdownMenu as Menu, InputGroup, Pagination } from "@cloudflare/kumo"
import { DotsThree, MagnifyingGlass } from "@phosphor-icons/react"
import { perPage, recordFields, recordLabels, type DnsDiff, type DnsListing, type DnsRecord } from "../dns"

interface SearchProps {
  label: string
  value: string
  change: (value: string) => void
}

export function Search({ label, value, change }: SearchProps) {
  return (
    <InputGroup className="dns-search">
      <InputGroup.Addon><MagnifyingGlass size={16} aria-hidden /></InputGroup.Addon>
      <InputGroup.Input
        type="search" aria-label={label} placeholder={label}
        value={value} onChange={(e) => change(e.target.value)}
      />
    </InputGroup>
  )
}

export function More({ label, children, disabled }: { label: string; children: ReactNode; disabled?: boolean }) {
  return (
    <Menu>
      <Menu.Trigger render={<Button size="sm" shape="square" disabled={disabled} aria-label={label} />}>
        <DotsThree size={18} weight="bold" aria-hidden />
      </Menu.Trigger>
      <Menu.Content align="end">{children}</Menu.Content>
    </Menu>
  )
}

interface PagerProps {
  page: number
  total: number
  unit: string
  select: (page: number) => void
}

export function Pager({ total, unit, page, select }: PagerProps) {
  if (!total) return null
  const count = <>共 {total} {unit}</>
  const pages = Math.ceil(total / perPage)
  if (pages === 1) return <p className="muted">{count}</p>
  return (
    <Pagination
      className="dns-pager" page={page} setPage={select} perPage={perPage} totalCount={total}
      labels={{
        navigation: "分页", firstPage: "第一页", previousPage: "上一页",
        nextPage: "下一页", lastPage: "最后一页", pageNumber: "页码",
      }}
    >
      <Pagination.Info>{() => <>{count} · 第 {page} / {pages} 页</>}</Pagination.Info>
      <Pagination.Controls />
    </Pagination>
  )
}

export function slicePage<T>(items: T[], current: number) {
  const page = Math.min(current, Math.ceil(items.length / perPage)) || 1
  return { page, rows: items.slice((page - 1) * perPage, page * perPage) }
}

type Field = keyof typeof recordLabels

function show(record: DnsRecord, field: Field, lines: Map<string, string>) {
  if (field === "ttl") return record.ttl === 0 ? "自动" : record.ttl + " 秒"
  if (field === "enabled") return record.enabled ? "启用" : "停用"
  if (field === "proxied") return record.proxied ? "开启" : "关闭"
  if (field === "line") {
    const name = lines.get(record.line)
    return name && name !== record.line ? name + (record.line ? " (" + record.line + ")" : "") : record.line || "默认"
  }
  return record[field] === "" || record[field] == null ? "（空）" : String(record[field])
}

function labelsFor({ before, after }: DnsDiff) {
  if (before && after) return recordFields.filter((k) => before[k] !== after[k])
  const record = before ?? after
  return recordFields.filter((k) => record && record[k] != null && record[k] !== "" && (k !== "proxied" || record.proxied))
}

export function RecordDiff({ details, lines = [] }: { details: DnsDiff[]; lines?: DnsListing["lines"] }) {
  const names = new Map(lines.map((l) => [l.id, l.name]))
  return (
    <ol className="dns-diff">
      {details.map(({ before, after }, index) => {
        const original = before ?? after
        if (!original) return null
        const labels = labelsFor({ before, after })
        return (
          <li key={index}>
            <strong>
              {before ? after ? "修改" : "删除" : "添加"} {original.type} · {original.name}
              {before && after && (before.line || lines.length > 0) && !labels.includes("line")
                ? " · " + show(before, "line", names) : ""}
            </strong>
            {before && after && !labels.includes("value") && (
              <p className="body-text">{original.value}</p>
            )}
            <dl>
              {labels.map((field) => (
                <div key={field}>
                  <dt>{recordLabels[field]}</dt>
                  <dd className="body-text">
                    {before && <span>{show(before, field, names)}</span>}
                    {before && after && <span className="muted"> → </span>}
                    {after && <span>{show(after, field, names)}</span>}
                  </dd>
                </div>
              ))}
            </dl>
          </li>
        )
      })}
    </ol>
  )
}
