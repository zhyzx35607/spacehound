# 离线过境日历样例

`targets.json` 是可重复运行的合成目标记录。它包含目标的基本轨道元数据和预先计算的 `pass_windows`，运行查询时不需要网络连接、星历服务或在线 API。

在仓库根目录运行以下命令，可将东京观测点在指定时间范围内的窗口写入 iCalendar 文件：

```sh
spacehound pass-windows examples/pass_calendar/targets.json \
  --latitude 35 --longitude 139 \
  --start 2026-12-23T10:00:00Z \
  --end 2026-12-23T12:10:00Z \
  --ics /tmp/spacehound-pass.ics
```

窗口没有命中时也会生成只有 `VCALENDAR` 外壳的合法 `.ics` 文件。`--ics -`（或单独写 `--ics`）把 iCalendar 文本写到标准输出。
