import type { Hook } from "../api"

export interface HookPreset extends Pick<Hook, "fields" | "template"> {
  label: string
  sample: Record<string, unknown>
}

export const hookPresets: HookPreset[] = [
  {
    label: "GitHub 版本发布",
    fields: {
      name: "repository.name",
      version: "release.tag_name",
      action: { path: "action", default: "release" },
      link: { path: "release.html_url", optional: true },
    },
    template: { title: "$name · $action", content: "版本号 $version", url: "$link" },
    sample: {
      repository: { name: "Gateway" },
      action: "published",
      release: { tag_name: "v1.2.0", html_url: "https://example.org/releases/v1.2.0" },
    },
  },
  {
    label: "GitLab 流水线",
    fields: {
      name: "project.name",
      branch: "object_attributes.ref",
      status: "object_attributes.status",
      link: { path: "object_attributes.url", optional: true },
    },
    template: { title: "$name · $branch", content: "流水线状态 $status", url: "$link" },
    sample: {
      project: { name: "Gateway" },
      object_attributes: { ref: "main", status: "success", url: "https://example.org/pipelines/42" },
    },
  },
  {
    label: "Grafana 告警",
    fields: {
      status: "status",
      names: { path: "alerts.#.labels.alertname", join: "、", default: "告警通知" },
      summary: { path: "alerts.#(status==\"firing\").annotations.summary", optional: true },
      link: { path: "externalURL", optional: true },
    },
    template: { title: "Grafana · $status", content: "$names\n$summary", url: "$link" },
    sample: {
      status: "firing",
      alerts: [
        { status: "firing", labels: { alertname: "负载过高" }, annotations: { summary: "请检查主机负载" } },
        { status: "firing", labels: { alertname: "磁盘空间不足" } },
      ],
      externalURL: "https://example.org/alerting",
    },
  },
  {
    label: "Uptime Kuma 监控",
    fields: { name: { path: "monitor.name", default: "Uptime Kuma" }, message: "msg" },
    template: { title: "$name", content: "$message" },
    sample: { monitor: { name: "网站可用性" }, heartbeat: { status: 0 }, msg: "网站访问超时" },
  },
]

// Stored rules don't contain the user's example payload. Match by field name
// and path to give a useful starting sample when the rule is opened again.
export function sampleFor(hook?: Hook) {
  if (!hook) return {}
  const path = (field: Hook["fields"][string]) => typeof field === "string" ? field : field.path
  return hookPresets.find((p) =>
    Object.entries(p.fields).every(([key, value]) =>
      Object.hasOwn(hook.fields, key) && path(hook.fields[key]) === path(value),
    ),
  )?.sample ?? {}
}
