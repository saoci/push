import type { ReactNode } from "react"
import { InputGroup, LayerCard, Link, Pagination, Toolbar } from "@cloudflare/kumo"
import { ArrowRight, Funnel, MagnifyingGlass } from "@phosphor-icons/react"

export function ViewAll({ href, label }: { href: string; label: string }) {
  return (
    <Link href={href} variant="current" className="view-all" aria-label={label}>
      查看全部<ArrowRight size={16} aria-hidden />
    </Link>
  )
}

// Keep both sections directly under LayerCard so Kumo applies its layered layout.
export function ListPanel({ toolbar, children }: { toolbar?: ReactNode; children: ReactNode }) {
  return (
    <LayerCard className="list-panel">
      {toolbar && <LayerCard.Secondary className="panel-head">{toolbar}</LayerCard.Secondary>}
      <LayerCard.Primary className="flush">{children}</LayerCard.Primary>
    </LayerCard>
  )
}

interface SectionProps {
  title: ReactNode
  actions?: ReactNode
  bodyClassName?: string
  children: ReactNode
}

export function SectionPanel({ title, actions, bodyClassName = "guide-panel", children }: SectionProps) {
  return (
    <ListPanel toolbar={<><h2 className="inline-item">{title}</h2>{actions}</>}>
      <div className={bodyClassName}>{children}</div>
    </ListPanel>
  )
}

interface SearchProps {
  label: string
  placeholder?: string
  value: string
  change?: (value: string) => void
  filters?: { label: string; count: number; open: boolean; toggle?: () => void }
}

export function ListSearch({ label, placeholder = label, value, change, filters }: SearchProps) {
  const input = {
    type: "search", "aria-label": label, placeholder, value,
    onChange: (event: React.ChangeEvent<HTMLInputElement>) => change?.(event.target.value),
  }
  const field = [
    <InputGroup.Addon key="icon"><MagnifyingGlass size={16} aria-hidden /></InputGroup.Addon>,
    <InputGroup.Input key="input" {...input} />,
  ]
  if (!filters) return <InputGroup className="list-search" disabled={!change}>{field}</InputGroup>
  return (
    <Toolbar className="list-search" aria-label={filters.label}>
      <Toolbar.InputGroup className="search-field" disabled={!change}>{field}</Toolbar.InputGroup>
      <Toolbar.Button
        icon={Funnel}
        disabled={!filters.toggle}
        className={filters.count || filters.open ? "text-action" : undefined}
        aria-expanded={filters.open}
        onClick={filters.toggle}
      >
        筛选{filters.count > 0 && " (" + filters.count + ")"}
      </Toolbar.Button>
    </Toolbar>
  )
}

interface PaginationProps {
  label?: string
  page: number
  total: number
  perPage: number
  unit: string
  select: (page: number) => void
}

export function ListPagination({ label = "分页", total, unit, page, perPage, select }: PaginationProps) {
  if (!total) return null
  const pages = Math.ceil(total / perPage)
  return (
    <Pagination
      className="pagination" page={page} setPage={select} perPage={perPage} totalCount={total}
      labels={{
        navigation: label, firstPage: "第一页", previousPage: "上一页",
        nextPage: "下一页", lastPage: "最后一页", pageNumber: "页码",
      }}
    >
      <Pagination.Info>
        {() => <>共 {total} {unit}{pages > 1 && ` · 第 ${page} / ${pages} 页`}</>}
      </Pagination.Info>
      {pages > 1 && <Pagination.Controls />}
    </Pagination>
  )
}
