# Performance status · 性能进展

**5 of 14 comparisons met the target in a historical Linux lab run.** These figures describe the internal dev.5 kernel experiment on one machine using isolated network namespaces. The v1.0.0 binaries still need an independent comparison. Results do not establish WAN latency, proxy throughput or production readiness.

以下是历史 dev.5 内核实验的全部 14 项对照。5 项通过，9 项未通过。正式发行包仍需独立复测。回环转发、ICMP、公网应用层代理及 IP 隧道分开统计。

| Metric · 指标 | Target | Rounds | vs WireGuard | vs OpenVPN DCO |
| --- | ---: | ---: | ---: | ---: |
| Download · 下载 | 20% | 30 | **+42.0%** | +19.0% |
| Upload · 上传 | 20% | 30 | **+42.2%** | +13.1% |
| Bidirectional per direction · 双向每方向 | 20% | 30 | **+35.3%** | +11.6% |
| Idle P95 · 空载 P95 | 20% | 30 | **+41.2%** | −3.0% |
| CPU time per byte · 单位数据 CPU 时间 | 15% | 30 | **+43.9%** | +13.6% |
| Impaired download · 弱网下载 | 30% | 10 | −10.8% | +2.6% |
| Mixed-load excess P95 · 混合负载额外 P95 | 30% | 10 | +16.9% | +19.1% |

**Bold** marks a pass. Positive values favor AeroP. Percentages compare medians, with lower latency and CPU cost counted as gains. Each round randomized order, reused tunnels and opened fresh application connections. A two-sided sign test on paired differences against the target used a threshold of 0.05/14. Consecutive rounds on the same machine may be correlated.

加粗为通过项，正数代表 AeroP 占优。每轮随机排列三方顺序，复用隧道并新建应用连接。表中幅度按中位数计算。将目标倍率应用于每一轮的对照值，再对配对差值进行双侧符号检验，平局剔除，显著性阈值为 0.05/14。同机相邻轮次可能相关。

## Open checks · 待验证

- Repeat all 14 comparisons independently with the same inner congestion control, queue management and egress budgets. Repeat the 72-hour stability test on the release build.
- Measure idle, upload, download and simultaneous load separately. Report application RTT median, P95, P99, jitter, loss and single-stream and multi-stream goodput. The 2 ms median additional RTT goal remains unverified.

复测时统一内层拥塞控制、队列管理与出口预算。单独验证连续 72 小时稳定性，记录四类负载下的应用层尾延迟、抖动、丢包和单流、多流吞吐。尚未证实额外 RTT 中位数能稳定控制在 2 ms 内。
