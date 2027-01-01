# Security and scope

AeroP 1.0.0 is for controlled research. Independent security review and production qualification are pending.

- Keep test credentials, control keys and traffic captures private. Restrict access to the working directory. Use separate identities for each endpoint and check peer identities over a trusted channel.
- Bind benchmark listeners to loopback. The optional raw TCP benchmark tag travels in cleartext. Never reuse a control key as a tag.
- Configure explicit forwarding targets. Policy updates apply to new streams. Close existing sessions when revoking access.
- TUN setup does not manage DNS, firewall rules, default routes or NAT. Test cleanup and isolation before granting device privileges.
- Run the experimental [Linux kernel channel](docs/kernel.md) only in dedicated disposable network namespaces without a default route. Rekeying can interrupt traffic. A forced shutdown can leave network state behind.
- For suspected vulnerabilities, contact the maintainer privately. Share the version, platform, sanitized reproduction steps and impact. Keep sensitive details out of public issues.

## 安全与适用边界

当前版本用于授权研发和隔离验证。尚未经过独立安全审计，不能作为生产就绪版本发布。

- Linux kernel 子命令只供无默认路由、专用且可整体销毁的网络命名空间。只在双方均受控、外层策略明确的环境测试。需要管理权限。不得与其他业务混用。系统命令超时、强制退出、密钥轮换可能短暂中断或留下状态，详见 [内核通道](docs/kernel.md)。
- 证书认证采用 rustls 与 Quinn 的 ring 提供方。AeroP/1 固定 TLS 1.3，禁用早期业务。AeroP/2 依赖 BoringTun 的既有加密会话，独立公钥需通过可信渠道核对。请勿共享静态私钥、控制密钥或测试身份。
- 默认转发名单为空。aerop-bench 的专用探针只用于有限时间的受控基准。公开的原始 TCP 探针使用单独、可丢弃的标签，标签以明文传输，不能作为生产鉴权。切勿使用控制密钥代替探针标签。
- 使用受保护的工作目录。Linux 的 init 以 0700 创建凭据目录。Windows 继承父目录 ACL。命名管道通过挑战应答认证，消息内容未单独加密。共享主机应另行验证账户隔离和访问权限。
- TUN 隧道限定对端地址，固定 IPv4 /24、IPv6 /64 与 MTU 1280。实验性 Linux 内核通道可单独协商 MTU。不会自动接管 DNS、全局路由、出口 NAT 或防火墙。需要额外验证路由冲突、全局出口策略、异常退出后残留以及 DNS 泄露风险。
- 系统级 TUN 的一次部署只服务一个点对点对端。服务端若信任多个客户端，配置独立 CA 或 client_sha256 限定可建立隧道的身份。配置热更新只影响新建流。撤销现有访问时同时关闭原会话。
- 退出后旧 TCP 连接不能续传，未完成请求需由业务端判断能否重试。跨平台切网、真实多网卡、跨 NAT 漂移及服务端轮换证书仍需测试。
- RustSec 数据库检查仅覆盖 Cargo.lock 的已公开公告。按目标整理的许可证清单供复核，未完成发布前法律审查。长测通过前不把中间结果记作合格。

问题报告应包含版本、系统、可重现步骤和脱敏后的错误类别。请勿附带可登录的配置、密钥、令牌、会话数据或完整流量内容。
