# AeroP/3 security · 安全边界

Use a dedicated CA for each pair. Keep private keys, machine configurations and traffic captures out of source control, releases and issue reports. Use a trusted channel to provision endpoint directories. Restrict access to the local identity directory, including inherited ACLs on Windows. Only load verified Wintun binaries.

Linux kernel code executes with machine-wide privileges. Use a disposable test host and dedicated network namespaces without default routes. Do not load an unsigned module on a shared or production system. Report suspected vulnerabilities privately with sanitized reproduction steps.

每对端点使用独立 CA，每端仅持有本端密钥。不要上传身份目录、本机配置或抓包。Windows 应限制身份目录 ACL 并验证 Wintun DLL 来源。Linux 内核模块只能在专用可销毁的测试环境中加载，隧道使用无默认路由的独立网络命名空间。请私下报告安全问题并去除敏感信息。详见[线协议和安全假设](docs/p3-wire.md)。

VPN gateways enable system forwarding and install scoped NAT and filtering rules. Use a dedicated Linux host. Check for conflicting routing, DNS or firewall managers before connecting. Do not use --once when protection must survive disconnects. Review [operating limits](docs/vpn.md) and [test coverage](docs/vpn-validation.md) before deployment.
