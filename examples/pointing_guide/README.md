# 离线过境观测方向样例

Spacehound 运行本样例时只使用 `targets.json` 中固定的预计算数据，不访问网络或在线星历，也不读取系统当前时间。Cargo 首次构建可能联网下载依赖。在仓库根目录执行以下命令即可复现。

- 观测地点固定为赤道与本初子午线交点：纬度 `0°`、经度 `0°`，WGS84 海拔按 `0` 米。
- 日期固定为 `2026-12-23`；输入和输出时间均为 UTC（`Z`），不是电脑的本地时间。
- `guide-long` 是 4 分 30 秒的合成窗口，最高点在 `10:02:30Z`，不在逐分钟采样时刻。
- `guide-short` 是 30 秒的合成窗口，最高点在 `10:10:15Z`，仍应输出起点、最高点、终点。
- `guide-no-track` 只有窗口与轨道元数据，用来展示缺少轨迹时的提示；不会据此猜测方向。

## 查看逐分钟指引

```sh
cargo run --locked --quiet --bin spacehound -- pass-windows \
  examples/pointing_guide/targets.json \
  --latitude 0 --longitude 0 \
  --start 2026-12-23T10:00:00Z \
  --end 2026-12-23T10:05:00Z \
  --target-id guide-long --pointing
```

指引包含起点、最高点、终点，以及从窗口起点 `10:00:15Z` 起每隔 60 秒的方向。各行同时显示中文方位名、方位角和仰角；最高点应为 `10:02:30Z`，仰角约 `78.7°`。查询按窗口重叠筛选，输出的是完整命中窗口，而不是裁切后的查询区间。

方位角以真北为 `0°`，向东顺时针增加；东、南、西分别为 `90°`、`180°`、`270°`。仰角以地平线为 `0°`、天顶为 `90°`。正好经过天顶时，方位角未定义，不应把占位值理解为北方。

## 验证不足一分钟的窗口

```sh
cargo run --locked --quiet --bin spacehound -- pass-windows \
  examples/pointing_guide/targets.json \
  --latitude 0 --longitude 0 \
  --start 2026-12-23T10:10:00Z \
  --end 2026-12-23T10:10:30Z \
  --target-id guide-short --pointing
```

这条命令没有完整的分钟间隔，但仍保留 `10:10:00Z` 起点、`10:10:15Z` 最高点和 `10:10:30Z` 终点三种角色。

## 缺少轨迹时不推测方向

以下命令用于验证缺少轨迹时的错误处理，预期退出码为 `1`（非零），诊断写到标准错误：

```sh
cargo run --locked --quiet --bin spacehound -- pass-windows \
  examples/pointing_guide/targets.json \
  --latitude 0 --longitude 0 \
  --start 2026-12-23T10:20:00Z \
  --end 2026-12-23T10:24:00Z \
  --target-id guide-no-track --pointing
```

诊断会说明未提供轨迹、无法计算方向。去掉 `--pointing` 仍可查看原有窗口表格。仅有高度、倾角、窗口时间或预先记录的最大仰角，不能确定目标在各时刻的方向。

## 保留日历导出

`--pointing` 和 `--ics` 互斥；需要日历时另执行一次查询：

```sh
output_dir="$(mktemp -d)"
cargo run --locked --quiet --bin spacehound -- pass-windows \
  examples/pointing_guide/targets.json \
  --latitude 0 --longitude 0 \
  --start 2026-12-23T10:00:00Z \
  --end 2026-12-23T10:05:00Z \
  --target-id guide-long --ics "$output_dir/pointing-guide.ics"
printf '日历文件：%s\n' "$output_dir/pointing-guide.ics"
```

日历事件仍使用 UTC，并保留输入窗口的完整起止时间。导入客户端时应核对客户端显示时区。

## 数据格式与适用范围

窗口的 `track` 数组按时间严格递增。每个采样点的 `time` 带有时区，`x_km`、`y_km`、`z_km` 是以千米为单位的 WGS84 地固坐标；非瞬时窗口至少需要两个点，且必须覆盖窗口起点和终点。真实业务数据应由可信的既有离线计算流程提供，不能把经纬度、惯性坐标或米直接填入这些字段。

Spacehound 在相邻轨迹点间进行线性插值，再转换为观测地点的方位角与仰角；不从 `orbit` 传播轨道，也不生成缺失的轨迹。本样例两条带轨迹的窗口使用人为构造的地固直线，`orbit` 留空，**不是真实卫星轨道或实星预报**。`max_elevation_deg` 仅保留给原有窗口表格与日历使用，指引最高点根据轨迹另行计算。

**几何过境不保证肉眼可见。** 此处不计算太阳照射、地影、目标亮度、天气或遮挡；不要把合成样例或几何方向指引当作肉眼可见性承诺。
