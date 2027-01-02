import { Empty, Table, Tooltip } from "@cloudflare/kumo"
import { useRemote, type Counts, type Kind, type Message } from "../api"
import { Alert, ChannelName, statusLabels } from "./Common"
import { Line } from "./Loading"

interface Breakdown {
  channels: (Counts & {
    channel_id: number
    channel: string
    kind: Kind
    average_ms: number | null
    timed: number
  })[]
  failures: { failure_kind: NonNullable<Message["failure_kind"]>; error: string; count: number }[]
}

const headings = ["通道", "总量", "成功率", "失败率", "平均耗时"]
const percent = new Intl.NumberFormat("zh-CN", { style: "percent", maximumFractionDigits: 1 })

export function ChannelStats({ dates, revision }: { dates: Date[]; revision: number }) {
  const from = dates[0].getTime() / 1000
  const until = dates[dates.length - 1].getTime() / 1000
  const { data, loading, error } = useRemote<Breakdown>(
    "stats/channels?from=" + from + "&until=" + until,
    revision,
  )
  if (error) return <Alert text={error} />
  const pending = loading && !data
  if (!pending && !data?.channels.length) return <Empty className="panel-empty" size="sm" title="此时间范围内暂无投递记录" />
  return (
    <div className="channel-stats" aria-busy={pending}>
      {pending && <span role="status" aria-label="正在统计各通道投递结果" />}
      <p className="muted">
        成功率和失败率只统计已完成的投递。耗时从实际开始投递算起，排队时间及没有耗时的旧记录不计入平均值。
      </p>
      <Table className="stats-table" layout="fixed">
        <Table.Header>
          <Table.Row>
            {headings.map((label) => (
              <Table.Head key={label}>{label}</Table.Head>
            ))}
          </Table.Row>
        </Table.Header>
        <Table.Body aria-hidden={pending || undefined}>
          {pending ? [92, 72, 84].map((width) => (
            <Table.Row key={width}>
              {headings.map((label, i) => (
                <Table.Cell key={label}>
                  {i > 0 && <span className="stats-label">{label} </span>}
                  <Line width={i === 0 ? width : 40} />
                </Table.Cell>
              ))}
            </Table.Row>
          )) : data?.channels.map((ch) => {
            const done = ch.success + ch.failed
            const rate = (n: number) => done > 0 ? percent.format(n / done) : "—"
            return (
              <Table.Row key={ch.channel_id}>
                <Table.Cell><ChannelName kind={ch.kind} name={ch.channel} showLogo={false} /></Table.Cell>
                <Table.Cell><span className="stats-label">总量 </span>{ch.total}</Table.Cell>
                <Table.Cell>
                  <span className="stats-label">成功率 </span>
                  <Tooltip content={"成功 " + ch.success + " 次"} render={<span tabIndex={0} />}>
                    {rate(ch.success)}
                  </Tooltip>
                </Table.Cell>
                <Table.Cell>
                  <span className="stats-label">失败率 </span>
                  <Tooltip content={"失败 " + ch.failed + " 次"} render={<span tabIndex={0} />}>
                    {rate(ch.failed)}
                  </Tooltip>
                </Table.Cell>
                <Table.Cell>
                  <span className="stats-label">平均耗时 </span>
                  <Tooltip content={"有耗时记录 " + ch.timed + " 次"} render={<span tabIndex={0} />}>
                    {ch.average_ms == null ? "—" : Math.round(ch.average_ms) + " 毫秒"}
                  </Tooltip>
                </Table.Cell>
              </Table.Row>
            )
          })}
        </Table.Body>
      </Table>
      {data && data.failures.length > 0 && (
        <>
          <h2>常见失败原因</h2>
          <ol>
            {data.failures.map((f, i) => (
              <li key={f.failure_kind + f.error}>
                <span className="muted">{i + 1}</span>
                <span>{statusLabels[f.failure_kind]} · {f.error}</span>
                <strong>{f.count} 次</strong>
              </li>
            ))}
          </ol>
        </>
      )}
    </div>
  )
}
