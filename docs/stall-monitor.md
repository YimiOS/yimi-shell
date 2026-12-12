# 卡顿诊断采样

以桌面用户运行 `bash scripts/install-stall-monitor.sh` 安装并立即启动。
服务随用户登录启动，不依赖合成器或 Shell 生命周期，不需要重启桌面。
修改脚本后重新执行安装命令即可更新运行版本。

每 5 秒记录 `/proc` 中的系统内存、swap、PSI、负载与 Yimi 进程的
PID、启动标识、RSS、匿名内存、线程数、累计 CPU ticks。
swap 读写速率单位为页/秒；首条记录没有差分速率。
每 5 分钟保存内存占用前 20 个进程、D 状态进程和原始磁盘计数器；
内存可用量低于 768 MiB、内存或 I/O full PSI avg10 达到 5%，
或 swap 流量达到 256 页/秒时，快照间隔缩短到至少 60 秒。
触发条件只用于保留线索，不代表已确定卡顿原因。

日志为 JSONL：`${XDG_STATE_HOME:-~/.local/state}/yimi/stall-monitor/samples.jsonl`。
记录带本地时间偏移和启动后时间；8 MiB 轮转，最多 8 个文件，约 64 MiB。
日志只记录进程名称与资源计数，不记录命令行、窗口标题、文档或输入内容。
进程读取之间可能存在轻微时间差，进程退出时跳过该进程。

卡顿后记下大概时间，保留当前日志及轮转文件，以对照压力与进程变化。

```bash
systemctl --user status yimi-stall-monitor.service
journalctl --user -u yimi-stall-monitor.service
# 停止并取消下次登录启动
systemctl --user disable --now yimi-stall-monitor.service
```

手工验证单次采样：

```bash
python3 scripts/yimi-stall-monitor.py --once --log-dir /tmp/yimi-stall-check
```
