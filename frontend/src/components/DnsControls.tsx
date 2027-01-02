import type { MouseEvent, ReactNode } from "react"
import { Button, DropdownMenu as Menu } from "@cloudflare/kumo"
import { DotsThree } from "@phosphor-icons/react"
import { ListPagination } from "./ListControls"
import { perPage, recordFields, recordLabels, type DnsDiff, type DnsListing, type DnsRecord } from "../dns"

// Menu items render in a portal but React still bubbles their clicks through the table row.
export function onRowClick(action: () => void) {
  return (event: MouseEvent<HTMLTableRowElement>) => {
    const target = event.target
    if (!(target instanceof Element) || !event.currentTarget.contains(target)) return
    if (target.closest("button, a, input, label, [role=checkbox], [data-row-control]") || window.getSelection()?.toString()) return
    action()
  }
}

export function More({ label, children, disabled }: { label: string; children: ReactNode; disabled?: boolean }) {
  return (
    <Menu>
      <Menu.Trigger render={<Button variant="ghost" size="sm" shape="square" disabled={disabled} aria-label={label} />}>
        <DotsThree size={18} weight="bold" aria-hidden />
      </Menu.Trigger>
      <Menu.Content align="end">{children}</Menu.Content>
    </Menu>
  )
}

export function Pager(props: Omit<React.ComponentProps<typeof ListPagination>, "perPage">) {
  return <ListPagination {...props} perPage={perPage} />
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
