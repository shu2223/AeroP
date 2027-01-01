# AeroP 3.1 VPN 使用指南

VPN 使用一台带 IPv4 公网入口的 Linux 网关、一台客户端和一对独立身份。客户端可在家庭 NAT 后运行。外层 TCP 和 UDP 使用同一服务端端口，内层支持 IPv4 和 IPv6。Windows 使用 Wintun，Linux 使用 TUN。两端均设置 `kernel = false`。旧版 `init` 生成的点对点配置仍然有效。

## 生成身份和路由策略

在可信任的设备上执行一次。将下例的文档地址替换为服务器实际 IPv4 地址。目录必须不存在。

```sh
aerop3 init-vpn vpn-pair 192.0.2.25:42000 --dns 1.1.1.1 --dns 9.9.9.9
```

这会生成 `client` 和 `server` 两个独立目录。通过可信通道分别交给对应设备，限制目录的读取权限。不要将密钥交给对端。每个网关进程一次只服务这一对身份。默认网卡为 ap30 和 ap31。默认隧道网络为 10.83.0.0/31 和 fd83::/127，与本机冲突时须成对修改。服务端配置中的 `peer = "0.0.0.0:0"` 表示经过认证后学习客户端地址。

要使用分流，生成时增加一个或多个 `--route`，或断开后只修改客户端配置中的两项，保留已有身份。

```toml
mode = "split"
routes = ["8.8.8.0/24", "2606:4700::/32"]
```

分流按目标 IP 网段匹配，未命中走原网络。配置的 DNS 地址自动走隧道。恢复全局时设 `mode = "full"` 和 `routes = []`。不支持按进程或域名匹配。请使用公网网段，排除网关外层地址。默认 DNS 为 1.1.1.1。网关控制端口不能用 53 或 853。

## 启动 Linux 网关

在专用 Linux 服务器上准备 iproute2、nftables、TUN 设备和管理员权限。检查云防火墙和本机防火墙对所选入站 TCP、UDP 端口的许可。若 `command -v nft` 无输出，请先通过系统包管理器安装 nftables。已有防火墙的转发拒绝规则可能阻止 VPN 流量。程序不会清空这些规则或自动修改云防火墙。

```sh
aerop3 check server/p3.toml
sudo ./aerop3 run server/p3.toml
```

认证完成后自动配置转发、出口地址转换和回包状态检查。仅允许已认证客户端的隧道地址，不开放访问网关本机服务和私网。检测到 IPv6 出口才配置 IPv6 转发和地址转换。只有 IPv4 出口时，受保护的 IPv6 流量无法联网，客户端不会将其回退到物理网卡。建议使用独立服务器，避免与其他转发、容器或 VPN 服务共同管理系统参数。

## 启动客户端

Windows 需要管理员终端、已启用且允许本地规则的 Windows 防火墙和可信的 Wintun DLL。核对 DLL 的数字签名和来源后，在客户端 TOML 顶层填写实际绝对路径，例如 `wintun = 'C:\VPN\wintun.dll'`。运行前先断开有冲突的其他 VPN。不要通过依赖当前默认路由的远程桌面首次切换。

```powershell
.\aerop3.exe check .\client\p3.toml
.\aerop3.exe run .\client\p3.toml --duration 60
```

Linux 客户端需要 iproute2、nftables、TUN 和管理员权限。需要可工作的 systemd-resolved 或可独占管理的普通 /etc/resolv.conf 文件。独立网络命名空间需要单独挂载该文件。路由表 51883 和规则优先级 10830、10831 必须空闲。

```sh
sudo ./aerop3 run client/p3.toml --duration 60
```

首次测试建议限时，确认正常后可去掉 `--duration 60`。正常退出请按 Ctrl+C，Linux 也支持 SIGTERM。不要强杀进程。启动时就会保护目标流量，网络中断自动重连，遇到无法重试的错误时常驻客户端维持阻断直至手动退出。单次模式 `--once` 在会话结束或出错时直接退出并解除保护。日志每 10 秒记录本次会话的收发 IP 字节数和密钥代次，不记录浏览内容。

## 检查结果

- 用 HTTPS 出口 IP 查询核对网关地址，分流时分别选命中和未命中的地址。Windows 可用 `Find-NetRoute -RemoteIPAddress 1.1.1.1`，Linux 可用 `ip route get 1.1.1.1`。
- 检查系统解析和网站访问，确认重连期间受保护目标不会切换到其他网卡。端口 53 和 853 的直连 DNS 被阻断，分流下应用内自带的 HTTPS DNS 仍按目标 IP 路由。
- 退出后核对原网卡、DNS、路由和出口。异常关机、强杀进程或外部网络管理器改写配置可能需要人工清理。请只处理本次实例创建的对象，不要刷新整机防火墙。
- Linux 可检查 `nft list tables`、`ip rule`、`ip -6 rule` 和 `/run/aerop3_*` 内保存的原值。Windows 可检查防火墙规则组 `AeroP3-网卡名-进程号`、同名注释的 NRPT 策略和注册表 `HKLM:\SOFTWARE\AeroP3` 下对应网卡的记录。
