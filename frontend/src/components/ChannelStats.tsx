import { useRemote, type Counts, type Kind, type Message } from "../api"
import { Alert, ChannelName, statusLabels } from "./Common"
import { RowLoading } from "./Loading"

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

const percent = new Intl.NumberFormat("zh-CN", { style: "percent", maximumFractionDigits: 1 })

export function ChannelStats({ dates, revision }: { dates: Date[]; revision: number }) {
  const from = dates[0].getTime() / 1000
  const until = dates[dates.length - 1].getTime() / 1000
  const { data, loading, error } = useRemote<Breakdown>(
    "stats/channels?from=" + from + "&until=" + until,
    revision,
  )
  if (error) return <Alert text={error} />
  if (!data && loading) return <RowLoading label="正在统计各通道投递结果" />
  if (!data?.channels.length) return <p className="muted">此时间范围内暂无投递记录。</p>
  return (
    <div className="channel-stats">
      <p className="muted">
        成功率和失败率只统计已完成的投递。耗时从实际开始投递算起，排队时间及没有耗时的旧记录不计入平均值。
      </p>
      <div className="stats-row stats-header" aria-hidden>
        <span>通道</span><span>总量</span><span>成功率</span><span>失败率</span><span>平均耗时</span>
      </div>
      {data.channels.map((ch) => {
        const done = ch.success + ch.failed
        const rate = (n: number) => done > 0 ? percent.format(n / done) : "—"
        return (
          <div className="stats-row" key={ch.channel_id}>
            <ChannelName kind={ch.kind} name={ch.channel} />
            <span><span className="stats-label">总量 </span>{ch.total}</span>
            <span title={"成功 " + ch.success + " 次"}><span className="stats-label">成功率 </span>{rate(ch.success)}</span>
            <span title={"失败 " + ch.failed + " 次"}><span className="stats-label">失败率 </span>{rate(ch.failed)}</span>
            <span title={"有耗时记录 " + ch.timed + " 次"}>
              <span className="stats-label">平均耗时 </span>{ch.average_ms == null ? "—" : Math.round(ch.average_ms) + " 毫秒"}
            </span>
          </div>
        )
      })}
      {data.failures.length > 0 && (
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
