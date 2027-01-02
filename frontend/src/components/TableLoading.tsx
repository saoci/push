import { SkeletonLine, Table } from "@cloudflare/kumo"
import { Line } from "./Loading"
import { TableHeader, tableColumns, type TableLayout } from "./TableHeader"

const tableClasses = {
  recent: "messages",
  messages: "messages",
  zones: "dns-table dns-zones",
  accounts: "dns-table dns-accounts",
  changes: "dns-table dns-history",
  records: "dns-table dns-records",
}

export function TableLoading({ label, ...layout }: TableLayout & { label: string }) {
  const { kind } = layout
  const columns = tableColumns(layout)
  const messages = kind === "messages" || kind === "recent"
  const zones = kind === "zones"

  function cell(width: number, column: number, scale: number) {
    if (messages && column === 2) {
      return <SkeletonLine className={kind === "recent" ? "size-5 rounded-full" : "h-6 w-14 rounded-full"} />
    }
    if (messages && column === 4) return <SkeletonLine className="size-3 rounded-md" />
    const double = column === 1 && (zones || kind === "changes")
    const variable = column === (kind === "changes" || kind === "records" ? 1 : 0)
    const length = variable ? width * scale : width
    const action = column === columns.length - 1 && !messages && kind !== "changes"
    return (
      <>
        <Line width={length} height={action ? (zones ? 26 : 30) : 21} />
        {double && <div className="pending-subline"><Line width={width * 0.62} /></div>}
      </>
    )
  }

  return (
    <div className="pending-table" role="status" aria-label={label} aria-busy="true">
      <Table className={tableClasses[kind]} layout="fixed">
        <TableHeader {...layout} />
        <Table.Body aria-hidden>
          {[1, 0.72, 0.9, 0.56, 0.8].map((scale) => (
            <Table.Row key={scale}>
              {columns.map(([, width, role], i) => (
                <Table.Cell key={i} className={role === "count" ? "dns-zone-count" : undefined}>
                  {role === "expiry" && <span className="dns-small">到期 </span>}
                  {cell(width, i, scale)}
                  {role === "domains" && <span className="dns-small"> 个域名</span>}
                </Table.Cell>
              ))}
            </Table.Row>
          ))}
        </Table.Body>
      </Table>
    </div>
  )
}
