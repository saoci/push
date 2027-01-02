import type { ReactNode } from "react"
import { Checkbox, Table } from "@cloudflare/kumo"
import { ExpirySort } from "./PageControls"

export interface TableLayout {
  kind: "recent" | "messages" | "zones" | "accounts" | "changes" | "records"
  grouped?: boolean
  proxy?: boolean
  showStatus?: boolean
}

// Keep each header and its placeholder width together, including provider-specific columns.
type Column = [title: string, width: number, role?: "expiry" | "count" | "domains" | "actions" | "selection"]

export function tableColumns({ kind, grouped, proxy, showStatus }: TableLayout): Column[] {
  switch (kind) {
    case "recent":
    case "messages":
      return [
        ["消息标题", 196], [grouped ? "投递目标" : "通知通道", kind === "recent" ? 84 : 108],
        ["状态", kind === "recent" ? 20 : 58], ["发送时间", 146], ["", 12],
      ]
    case "zones":
      return [
        ["域名", 148], ["服务商 / 账号", 76], ["分组", 54],
        ["到期时间", 100, "expiry"], ["记录数", 30, "count"], ["", 60, "actions"],
      ]
    case "accounts":
      return [["账号", 100], ["服务商", 80], ["域名数", 36, "domains"], ["通知", 86], ["上次同步", 146], ["操作", 60]]
    case "changes":
      return [["时间", 146], ["域名", 120], ["操作", 96], ["结果", 46], ["通知", 46], ["操作详情", 30]]
    case "records": {
      const columns: Column[] = [["", 16, "selection"], ["主机记录", 70], ["类型", 40], ["记录值", 160], ["TTL", 36]]
      if (proxy) columns.push(["代理", 40])
      if (showStatus) columns.push(["状态", 38])
      columns.push(["操作", 64])
      return columns
    }
  }
}

interface HeaderProps extends TableLayout {
  sort?: "none" | "ascending" | "descending"
  sortButton?: ReactNode
  selection?: ReactNode
}

export function TableHeader(props: HeaderProps) {
  return (
    <Table.Header>
      <Table.Row>
        {tableColumns(props).map(([title, , role]) => {
          if (role === "expiry") return (
            <Table.Head key={role} aria-sort={props.sort ?? "none"}>{props.sortButton ?? <ExpirySort />}</Table.Head>
          )
          if (role === "count") return <Table.Head key={role} className="dns-zone-count">{title}</Table.Head>
          if (role === "actions") return <Table.Head key={role} aria-label="操作" />
          if (role === "selection") return (
            <Table.Head key="selection">
              {props.selection ?? <Checkbox aria-label="选择本页可编辑记录" checked={false} disabled />}
            </Table.Head>
          )
          return <Table.Head key={title}>{title}</Table.Head>
        })}
      </Table.Row>
    </Table.Header>
  )
}
