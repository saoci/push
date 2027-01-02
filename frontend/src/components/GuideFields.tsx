import { SectionPanel } from "./ListControls"

export function GuideFields() {
  return (
    <SectionPanel title="推送字段">
      <p>
        <code>/push</code> 支持 POST JSON、表单与 GET 查询参数，令牌通过 Authorization 请求头传递。
      </p>
      <dl>
        {[
          ["title", "标题可选，最多 200 个字符。"],
          [
            "content",
            "消息正文。支持 desp。仅传 description 时用它作为正文，摘要与正文共 1 至 12,000 个字符。",
          ],
          ["description", "摘要，和正文分别传递。也接受 short。"],
          [
            "channel",
            "指定通道或群组名称，多个名称用英文逗号分隔。JSON 也可用 channels 数组，展开后最多 16 个目标。",
          ],
          [
            "to",
            "可选接收人。群组按成员顺序用 | 分隔，空位使用默认值。能否指定接收人或 @all 取决于通道。",
          ],
          ["url", "可选 HTTP(S) 原文链接。"],
          ["render_mode", "raw 为纯文本，markdown 为富文本，code 为代码块。具体显示取决于接收平台。"],
          ["async", "传 true 时先排队，返回 uuid。关闭记录保存后仅支持同步外部投递。"],
          ["persisted", "是否已保存记录。queryable 为 false 时，当前凭证无法查询该批次。"],
          ["replayed", "为 true 表示命中原幂等键，未重复投递。"],
          ["diagnostic", "失败时提供脱敏错误码、检查建议和重试建议。duration_ms 为投递耗时。"],
          ["results", "同步投递失败时返回 HTTP 502。请检查每个目标的状态和 failure_kind。"],
          ["failure_kind", "rejected 表示明确失败，unknown 结果未知，partial 部分送达。后两种需先核实接收情况。"],
        ].map(([k, v]) => (
          <div key={k}>
            <dt>
              <code>{k}</code>
            </dt>
            <dd>{v}</dd>
          </div>
        ))}
      </dl>
    </SectionPanel>
  )
}
