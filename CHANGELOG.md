# Changelog · 更新记录

## v3.1.0 · 2027-01-02

新增用户态 Linux 公网网关、Windows 与 Linux 全局及 CIDR 分流客户端。支持客户端 NAT 映射学习、受保护的 DNS 路由、自动转发及地址转换、重连保护和定时退出。使用 [VPN 指南](docs/vpn.md) 生成配置。参阅[验证范围](docs/vpn-validation.md)。

## v3.0.0 · 2027-01-01

AeroP/3 is the only active implementation in this workspace. It includes the Rust SDK, CLI, Linux kernel module source and isolated test tools. Previously published tags remain available in Git.

当前工作区只包含 AeroP/3 的 Rust SDK、命令行、Linux 内核模块源码与隔离验证工具。既有发布标签保留在 Git 中。

### Linux 数据通道第 2 版

适配 Linux 7.0 与 6.12 的 UDP 隧道发送接口。新增 TCP 分段、小包低延迟路径、根据本端流量调整的跨核接收、批量出队及可选外层 UDP GSO。用户态程序版本为 3.0.0。测试工具增加原生后端记录、丢包诊断、等速对照与配对检验。本次发布保留以下限制。单向吞吐增幅未通过配对显著性检验，弱网性能未达到目标，Windows Wintun 实际网卡互通尚未验证。未进行长期稳定性测试。
