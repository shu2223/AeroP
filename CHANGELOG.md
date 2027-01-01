# Changelog · 更新记录

## v3.0.0 · 2027-01-01

AeroP/3 is the only active implementation in this workspace. It includes the Rust SDK, CLI, Linux kernel module source and isolated test tools. Previously published tags remain available in Git.

当前工作区只包含 AeroP/3 的 Rust SDK、命令行、Linux 内核模块源码与隔离验证工具。既有发布标签保留在 Git 中。

### Linux 数据通道第 2 版

适配 Linux 7.0 与 6.12 的 UDP 隧道发送接口。新增 TCP 分段、小包低延迟路径、根据本端流量调整的跨核接收、批量出队及可选外层 UDP GSO。用户态程序版本为 3.0.0。测试工具增加原生后端记录、丢包诊断、等速对照与配对检验。本次发布保留以下限制。单向吞吐增幅未通过配对显著性检验，弱网性能未达到目标，Windows Wintun 实际网卡互通尚未验证。未进行长期稳定性测试。
