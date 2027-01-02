# DNS 管理

在「DNS 管理」用同一控制台维护多个账号的域名和解析记录。账号、分组、检查和通知均由现有 Gateway 进程管理。管理入口只对已登录管理员开放。

## 接入一个账号

1. 在「服务商账号」点击「添加账号」，选择平台，填写名称和凭据。建议按环境或团队分别创建账号，只授予目标域名的列表、解析读取和所需的写权限。
2. 点击「验证连接」检查可读取的域名数量。保存时会再次验证并同步域名。部分平台还需要解析记录、线路、权重或备注的单独权限，建议先在测试域名完成一次新增、修改和删除。
3. 「变更后推送通知」默认开启，可跟随默认通道，也可以指定通道或群组。先用默认的本地收件箱检查效果。关闭消息保存时，请选择支持同步发送的外部通道。
4. 切换到「域名管理」，按账号、分组或域名搜索。点击「管理解析」读取最新记录。域名列表中的「…」可设置本地分组和编辑账号。修改分组不影响服务商。
5. 在服务商处新增、移出域名或调整权限后，点击「同步域名」或使用账号菜单中的「同步此账号」。同步成功后，以服务商返回的可见域名清单为准。丢失访问权限的域名可能随之移出本地清单。同步失败时保留上次清单。

同一个域名可以出现在多个账号下，同一账号也可能有多个同名托管区域。操作前核对账号名和区域编号。域名的记录数优先显示最近一次读取的数量，尚未读取时可能显示服务商提供的数量或「—」。移除账号只会删除本地绑定和快照。域名注册、添加托管区域、变更权威 NS 和删除托管区域请在服务商处操作。

## 服务商

共 23 个适配器，标识与 [dnsmgr 参考目录](https://github.com/netcccyun/dnsmgr/tree/21135012a59c8ec0209c5c61c8d4372836745c55/app/lib/dns) 对应。下表列出当前实现的入口和限制。具体可写类型、开关和必填字段由 [管理接口](api.md#dns-管理) 返回，也受服务商版本、套餐和实际权限影响。

| 服务商 | 标识 | 凭据与限制 |
| --- | --- | --- |
| 阿里云 DNS | `aliyun` | AccessKey ID 与 Secret。仅为已启用负载均衡的记录调整权重，备注与权重可能各自需要写权限 |
| 阿里云 ESA | `aliyunesa` | AccessKey ID 与 Secret，选择中国内地或新加坡接入点。限 NS 接入，已有记录不能直接改名，多地址和特殊源站只读。开启代理后由服务商管理 [TTL](https://help.aliyun.com/zh/edge-security-acceleration/esa/user-guide/introduction-of-dns-related-parameters) |
| 腾讯云 DNSPod | `dnspod` | 腾讯云 SecretId 与 SecretKey。线路和最低 TTL 受域名套餐限制 |
| 腾讯云 EdgeOne | `tencenteo` | 腾讯云 SecretId 与 SecretKey，选择国内或国际站。限 NS 接入，部分类型[权重为 0 时停止解析](https://cloud.tencent.com/document/api/1552/80720)，不设置权重请留空 |
| 百度云 DNS | `baidu` | Access Key ID 与 Secret。仅在新增时指定线路，[备注](https://intl.cloud.baidu.com/zh/doc/DNS/s/El4s7lssr-intl)最多 255 个字符 |
| 京东云 DNS | `jdcloud` | Access Key ID 与 Secret。资源关联记录只读 |
| 火山引擎 DNS | `huoshan` | Access Key ID 与 Secret。权重取决于记录集的负载均衡配置，备注最多 16 个字符 |
| AWS Route 53 | `aws` | Access Key ID 与 Secret Access Key，临时凭据还需 Session Token。切回长期凭据时勾选「移除已保存的 Session Token」。写入简单路由记录集，别名、健康检查和复杂路由只读 |
| Dynadot | `dynadot` | API Key，按账号要求放行出口 IP。仅编辑 Dynadot 托管的解析，写回整个区域并共用 TTL |
| 华为云 | `huawei` | Access Key ID 与 Secret Access Key。管理公网域名，记录集共享 TTL、启停状态、权重和备注 |
| PowerDNS | `powerdns` | Authoritative 服务地址与 API Key。服务编号默认 `localhost`，可带 `/api/v1`。同组记录共用 TTL 和备注，从区域只读。写后核对和外部通知会忽略[自动递增的 SOA 序列号](https://doc.powerdns.com/authoritative/domainmetadata.html#soa-edit-api) |
| 青云 RouteWize | `qingcloud` | Access Key ID 与 Secret Access Key。默认使用 `https://api.routewize.com`，可配置可信的 HTTPS 代理。权重模式限 A 和 CNAME |
| Spaceship | `spaceship` | API Key 与 API Secret。仅编辑自定义记录，改值时先添加再删除。中途失败可能同时保留两条记录 |
| Technitium | `technitium` | 管理地址和 API Token。可带 `/api`，仅编辑主区域与转发区域。同组记录[共用 TTL](https://github.com/TechnitiumSoftware/DnsServer/blob/master/DnsServerCore/Dns/Zones/AuthZone.cs#L367-L376)，可分别设置备注和启停。已签名主区域会过滤自动生成的 RRSIG、NSEC 和 NSEC3 |
| Cloudflare | `cloudflare` | 推荐限定区域的 API Token，授予区域读取与 DNS 编辑权限。全局 API Key 还需邮箱。代理记录使用自动 TTL |
| DNSLA | `dnsla` | API ID 与 API Secret。自定义权重仅适用于套餐支持的 A、AAAA、CNAME |
| 西部数码 | `west` | 用户名和 API 密码。可单独启停，编辑时仅支持改值或 TTL |
| 宝塔域名 | `bt` | 账号 ID、Access Key、Secret Key。MX 使用优先级 |
| NameSilo | `namesilo` | API Key。限该平台托管的解析，修改可能分配新的记录 ID。改类型需新建。[写入接口](https://www.namesilo.com/api-reference/pages?uid=dns%2Fdns-add-record)只为 MX 单列优先级，Gateway 仅编辑优先级为 0 的 SRV |
| GoEdge 智能 DNS | `goedge` | API 节点、Access Key ID、Access Key、账号类型、DNS 集群 ID。管理员可指定用户 ID |
| 彩虹聚合 DNS | `dnsmgr` | 另一实例的站点根地址、用户 ID 和 API 密钥。按对端的实际平台限制线路、启停、权重和备注。远端的华为云记录集、Dynadot 整域配置及嵌套的聚合实例仅供查看，编辑请用对应的直连适配器 |
| dynv6 | `dynv6` | REST API Token。由服务商管理 TTL，动态 IPv6 后缀记录只读 |
| HE DNS | `henet` | 网页用户名和密码。依赖 HTTPS 网页表单，页面结构变化、验证码或二次验证可能导致操作中止。动态解析记录只读 |

## 解析记录

- 主机记录填相对名称，例如 `www`、`_service._tcp` 或 `*`。根域名填 `@`。A 和 AAAA 分别使用 IPv4 和 IPv6，MX 单独填写优先级。SRV 的值形如 `10 5 443 service.example.org`，CAA 的值形如 `0 issue "letsencrypt.org"`。TXT 直接输入原文，空格有意义。
- `ttl` 使用秒数，`0` 仅在支持自动 TTL 的平台有效。线路用 `line` 的实际编号，权重为 `weight`，代理开关为 `proxied`，备注为 `remark`。启停只改变 `enabled`，不能与其他字段一起改动。服务商没有原生启停时不显示此操作。
- 可勾选同一域名的多条 A 或多条 AAAA 记录批量修改 IP，也可批量删除。每次最多 50 条。复制记录会生成一条新记录，需避免与原记录重复。
- 单记录接口直接修改所选记录。按记录集写入的平台需要保留同组其他值，共享设置不能只修改其中一条。整域写入会根据最新的完整区域重建请求。根 NS、SOA、受管记录、未知类型或无法无损写回的组合可能只读。
- 提交前先读取服务商当前状态，校验版本与整批计划，再写入变更记录。每完成一步都会回读并核对目标和其他记录。确认成功表示服务商接口已返回预期配置，递归解析器仍可能缓存旧值。外部工具可在检查和写入之间修改同一域名，建议避免多人同时改动同一记录集。
- 列表刷新失败时，能读取本地快照就显示上次成功读取的时间并禁用修改。版本过期会拒绝提交。出现「部分完成」或「结果未知」时，先在服务商核实，再根据最新列表决定是否需要补做。重启后 Gateway 不会重放未完成的 DNS 写入。

## 通知和外部检查

Gateway 提交的解析变更每批产生一个通知事件，包括账号、域名、时间、结果、已确认数量和脱敏的变更摘要。账号设置、分组和成功的域名同步只记入历史。重复的相同账号验证错误会合并提示。关闭账号通知后仍保留变更记录。

在「变更记录」分别查看操作结果与通知结果。固定通道或群组成员在提交后被修改时，待发送的通知会因版本变化而停止。跟随默认通道时，以通知进入投递队列时的默认配置为准。已保存的通知可以按批次在「消息记录」中查看。DNS 通知不自动创建公开分享链接。TXT、备注和识别出的验证值会隐藏，域名、主机名和普通 IP 仍可能出现在通知里，请选择可信的接收人。

「检查外部变更」默认关闭。每次开启后，后台分批读取该账号已同步的域名。每个域名以首次成功读取的结果为基准，不补发关闭期间的变化。后续大约每 15 分钟检查一次，手动刷新和写入前的读取也会更新基准。大量域名、服务商限流和网络延迟会拉长间隔，并增加服务商 API 调用量。两次检查之间发生又撤销的修改无法检测。检测到变化只记录并按需通知，不会自动改回。新增托管域名仍需手动同步。

同一账号的读写会依次执行。多个账号指向同一个托管区域时，请避免同时修改该区域。结果未知时，Gateway 保留最后确认的基准。下次检测到的差异可能包含上次未确认的写入。数据库中断后，服务会把已中止、仍未登记结果的变更标为「结果未知」，并按原通知设置处理。

## 网络与凭据

自建服务请填写最终的可信地址，不包含 URL 用户名、密码、查询参数或片段。默认只访问公网 HTTPS，禁止跳转和系统代理。确需访问内网的账号可为 Gateway 进程设置 `ALLOW_LOCAL_DNS=1`。仅配置了自定义服务地址的适配器可使用这项权限。HTTP 仅限允许的回环和私网地址，建议优先使用 HTTPS。容器内的 `127.0.0.1` 指向容器自身。此开关与 Webhook 和服务监控的内网权限相互独立。

密钥类字段只写。编辑时空白表示保留，更换服务地址会清空待提交的密钥，需重新输入。首次保存账号时 Gateway 在原数据目录创建独立的随机密钥。账号配置和解析快照使用 AES-256-GCM 加密后保存在 PostgreSQL。域名、账号名称、分组、时间和脱敏的变更摘要可在数据库中查询。配置导出不包含 DNS 数据。变更历史独立于消息留存策略，移除账号后仍保留。

## 备份与恢复

1. 停止 Gateway，备份 PostgreSQL、`DATA_DIR/admin.token` 和已生成的 `DATA_DIR/dns.key`。Compose 和示例 Docker Run 使用宿主机的 `./data/`。将密钥与数据库备份分开保管。
2. 恢复同一时点的数据库及其匹配文件，在启动前确认 `dns.key` 是原始的 32 字节文件。Unix 上仅运行账号可读写（`0600`），禁止软链接和硬链接。使用容器时沿用原来的数据挂载。
3. 启动一个 Gateway 实例，在「服务商账号」核对连接，抽查域名与解析。密钥缺失、权限异常或无法匹配时，从备份恢复密钥。修改管理令牌无法解密 DNS 数据。

## 验证范围

23 个适配器均有本地协议或回环 HTTP 测试。自动化测试在隔离 PostgreSQL 中检查管理员权限、账号隔离、版本冲突、批量中断、重启恢复、通知路由和脱敏。

另外用本机 PowerDNS Authoritative 5.1.8 的独立 `gateway.test` 区域联调了发布构建。已验证 A、AAAA、CNAME、MX、SRV、CAA、带引号及多字节字符的长 TXT，覆盖增删改、启停、共享记录集和外部变更。测试群组的本地收件箱和回环 Webhook 均收到脱敏通知。

其余 22 个适配器尚未用真实账号联调。涉及整域写回、多个共享值或特殊套餐时，请先用可恢复的测试域名验证。

[参考项目和许可](third-party.md)
