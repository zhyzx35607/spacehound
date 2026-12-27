# 本地磁盘空间检查工具

Spacehound 在本机扫描目录，帮助你查看空间占用、定位大文件、重复文件和硬链接路径，并比较不同时期的扫描结果。扫描、检查和比较命令只读取文件，不会删除或移动文件；空目录命令仅在逐项确认后删除空目录本身，不会递归删除内容。

## 功能

- 递归统计目录大小、文件类型和大文件，按扩展名查看完整文件清单并导出 CSV，同时汇总视频、图片、音频、压缩包等类别的数量与空间占比。
- 使用 `scan --files` 查看文件清单，可按逻辑大小、最后修改时间或完整路径排序，并用 `--limit N` 快速查看前 N 个目标。
- 在本地扫描结果中按文件名或路径片段筛选文件，并将当前匹配项导出为 CSV；筛选与导出复用同一次扫描，不依赖在线数据。
- 将扫描结果保存为 JSON 报告，包含目录占用、文件类型汇总和最大文件；可分享报告文件并重新查看，无需再次扫描原目录。
- 生成目录占用层级报告，可限制显示深度、按占用或路径排序，或按累计占用列出全局前 N 个目录，并导出 CSV 或 Markdown。
- 生成按占用排序的目录树状图，可在终端或本地网页中逐层检查目录和文件。
- 先按大小筛选候选文件，再通过 BLAKE3 内容哈希确认重复文件。结果显示重复占用和保留一个副本后的可释放空间；硬链接不会被重复计入可释放空间。
- 在目录扫描结果中按文件系统身份列出硬链接组、共享路径和去重后的实际分配空间；单文件检查还报告系统链接数及扫描完整性。
- 在 Linux 上查找仍被进程文件描述符持有的已删除普通文件，显示进程、原路径、逻辑大小与按文件身份去重的实际分配空间。
- 按最小大小、目录和扩展名筛选大文件；CLI 默认显示或导出前 10 个结果，可按逻辑大小、实际分配空间或目录排序；网页默认显示前 10 个匹配结果，可调整上限、按大小或目录排序，并导出当前显示或勾选项目的 CSV/Markdown 清单供人工核对；只报告，不删除。
- 按最后修改时间筛选归档候选文件，支持日历日期或相对天数（`Nd`），并可导出 CSV 或 Markdown；网页也可按修改日期筛选文件年龄明细。
- 按最小逻辑大小和未修改天数筛选长期未修改的大文件；只报告候选项，不自动删除。
- 递归查找空目录，可导出 CSV 清单；启用删除时逐项请求确认，只删除空目录本身。
- 按最后修改时间统计文件年龄，分为最近 30 天、30–180 天、180–365 天和一年以上，并可筛选、导出明细。
- 保存具名磁盘快照，直接与当前目录扫描对比，查看增长、缩减以及新增、删除和大小变化的文件；也可比较两份已保存快照。
- 从目标扫描记录中按观测地点和时间范围筛选预计算的过境窗口，支持目标 ID、地点半径限制和 iCalendar 导出；提供预计算地固轨迹时，还可显示起点、最高点、终点及逐分钟观测方向。
- 在本地网页中浏览扫描结果和快照差异，按空间变化查看目录，并下载变化清单。
- 将无法读取的目录标记为未完整扫描，避免把扫描遗漏误判为文件全部删除。

快照保存扫描根目录、扫描时间、目录信息，以及文件路径、逻辑大小、可用时的分配大小和最后修改时间。`.snapshot` 是 Spacehound 自有的二进制、平台相关格式，不是 JSON 或 CSV 导出文件；具名基线可与同一根目录的本次扫描比较，也可比较对应同一个扫描根目录的两份快照，并由兼容的平台读取。清单用于检查空间变化，不会触发清理操作。

## 安装与快速运行

以下步骤适用于 Linux 和 macOS。准备 Git、rustup 提供的稳定版 Rust 与 Cargo，以及系统 C 编译工具链。首次克隆和构建需要网络连接。在终端运行：

```sh
git clone https://github.com/zhyzx35607/spacehound.git
cd spacehound
rustup toolchain install stable
rustup override set stable
cargo install --path . --locked
```

安装后运行 `spacehound --help` 查看命令。扫描下载目录只需一条命令：

```sh
spacehound scan "$HOME/Downloads"
```

在仓库根目录中，安装后的命令也可以直接对脱敏样例查看前两个最大目标：

```sh
spacehound scan examples/ranked_targets --files --sort-by size --limit 2
```

只需验证新参数时，可一键运行仓库内的冒烟程序。它会自动构建 CLI，检查 `scan --help` 中的参数，并确认按大小降序只显示前两条样例记录：

```sh
cargo run --locked --bin smoke_spacehound_ranked_targets
```

扫描包含中文和空格的路径时，保留双引号，并将示例路径换成实际存在的目录：

```sh
spacehound scan "$HOME/下载/项目 资料"
```

扫描时可重复使用 `--exclude-dir <目录>` 排除多个目录；使用 `--preview-scope` 可在 CLI 预览扫描范围。例如：

```sh
spacehound scan "$HOME/Downloads" --exclude-dir node_modules --exclude-dir .git --preview-scope
```

网页端运行 `spacehound web "$HOME/Downloads"` 后，也可在扫描表单中配置要排除的目录并预览扫描范围，再启动扫描。

### 按条件筛选实时扫描并导出 CSV

`scan` 可在真实目录扫描后，按文件类别、扩展名、目录、文件名或路径片段以及最小逻辑大小筛选结果，并将当前匹配文件导出为 CSV。`--path-contains` 对完整路径进行不区分大小写的包含匹配，因此既可按文件名，也可按任意目录片段查找；筛选只检查本地扫描得到的路径，不读取文件内容。多个条件同时指定时，文件必须同时满足这些条件。以下示例导出下载目录中“资料/截图”下、大小至少为 1 MiB 的 PNG 图片；报告目录位于扫描目录之外：

```sh
mkdir -p "$HOME/spacehound-reports"
spacehound scan "$HOME/Downloads" \
  --file-type image \
  --extension .png \
  --directory "资料/截图" \
  --min-size 1048576 \
  --export-filtered-csv "$HOME/spacehound-reports/图片清单.csv"
```

按名称片段查找并导出当前匹配结果：

```sh
spacehound scan "$HOME/Downloads" \
  --path-contains invoice \
  --export-filtered-csv "$HOME/spacehound-reports/发票文件.csv"
```

仓库中的脱敏样例可用于确认大小写不敏感的名称匹配和 CSV 内容：

```sh
cargo run --locked -- scan examples/object_search \
  --path-contains target \
  --export-filtered-csv /tmp/spacehound-object-search.csv
cargo run --locked --bin smoke_spacehound_object_search
```

冒烟程序会构建并调用正式 `spacehound` CLI，检查终端结果与导出 CSV 均只含样例中匹配的两条路径。

`--file-type` 可选 `image`（图片）、`video`（视频）、`audio`（音频）、`archive`（压缩包）或 `other`（其他）；`--extension` 按扩展名筛选，例如 `.png`。`--directory` 可使用相对扫描根目录的路径，并包含该目录下的文件；`--min-size` 的单位是字节，按逻辑文件大小筛选。`--path-contains` 按文件名或完整路径中的任意片段筛选，不区分大小写；多个筛选条件同时指定时必须全部满足。没有文件符合条件时，命令会提示没有匹配的文件；可调整筛选条件后重试。

也可单独按路径片段筛选并导出 CSV。以下样例中，查询 `cAsE` 会匹配文件名或目录名包含 `case` 的两项，不匹配 `notes/general.txt`：

```sh
cargo run --locked -- scan examples/object_search \
  --path-contains cAsE \
  --export-filtered-csv /tmp/spacehound-object-search.csv
```

网页也可筛选并下载真实扫描结果：运行 `spacehound web "$HOME/Downloads"`，在“按扩展名占用”区域填写文件类别、文件名或路径片段、扩展名、目录和最小大小（字节），然后点击“筛选”。路径片段（包括旧链接中的 `type_path`）保持大小写不敏感的任意路径包含匹配；目录则匹配该目录及其子目录。“下载当前结果 CSV”导出筛选后的扩展名汇总，“下载文件清单 CSV”导出匹配文件清单；无匹配结果时，页面会显示提示。

按扩展名查看文件类型占用和该组的完整文件清单：

```sh
spacehound types "$HOME/Downloads" --extension .jpg
```

也可以不安装命令，直接在仓库根目录用 Cargo 构建并扫描。首次运行会自动编译程序：

```sh
cargo run --locked -- scan "$HOME/Downloads"
```

扫描只读取文件和目录，不会修改、删除或移动源文件。默认占用按文件的逻辑字节大小统计。将 `$HOME/Downloads` 换成要检查的目录；路径中含空格时保留双引号。需要保存扫描结果时，使用扫描目录之外的输出位置：

```sh
mkdir -p "$HOME/spacehound-reports"
spacehound scan "$HOME/Downloads" --output "$HOME/spacehound-reports/baseline.snapshot"
```

在临时样例目录中一键验证扫描功能，而不使用个人文件：

```sh
bash scripts/smoke_scan.sh
```

该脚本需要 Bash 和 Python 3，会自动编译程序、创建并扫描临时文件、核对结果和源文件未被改动，然后清理临时目录。

如果安装后仍提示找不到 `spacehound`，检查 Cargo 可执行文件目录（默认是 `$HOME/.cargo/bin`）是否已加入 `PATH`，并重新打开终端。也可继续使用 `cargo run --locked -- ...` 在仓库根目录运行。

开发或修改源码时，可在仓库根目录运行完整检查和 release 构建：

```sh
rustup toolchain install stable --component rustfmt --component clippy
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --workspace
cargo test --all --locked
cargo run -- --help
cargo build --release --locked --bin spacehound
```

`cargo test --workspace` 运行工作区测试；`cargo test --all --locked` 与 CI 的测试命令一致。`cargo run -- --help` 会启动 CLI 并显示命令帮助，不会扫描或修改文件。

后续 `cargo run`、构建和检查命令均在包含 `Cargo.toml` 的仓库根目录执行。

### 用临时目录验证扫描

在仓库根目录运行以下命令（需要已安装 Rust 和 Cargo）。首次运行会构建程序；命令创建两份大小已知的文件，不需要先准备下载目录或个人数据，并会自动核对扫描摘要和大文件排行：

```sh
(
set -eu
tmp=$(mktemp -d)
trap 'find "$tmp" -depth -delete' EXIT
tmp=$(cd "$tmp" && pwd -P)
scan_root="$tmp/扫描 样例"
mkdir -p "$scan_root/资料"
printf 'small-file' > "$scan_root/说明.txt"
printf 'large-file-for-scan-smoke' > "$scan_root/资料/已知大小.bin"
output=$(cargo run --locked --quiet -- scan "$scan_root")
if ! printf '%s\n' "$output" | grep -Fq '总占用 35 B · 2 个文件 · 2 个目录'; then
    printf '%s\n' "$output" >&2
    echo '扫描摘要与预期不符' >&2
    exit 1
fi
if ! printf '%s\n' "$output" | grep -F "$scan_root/资料/已知大小.bin" | grep -Fq '25 B'; then
    printf '%s\n' "$output" >&2
    echo '大文件排行与预期不符' >&2
    exit 1
fi
printf '%s\n' "$output"
)
```

预期输出为 `总占用 35 B · 2 个文件 · 2 个目录`，大小按逻辑字节统计。扫描根目录 `扫描 样例` 同时包含中文和空格；目录数包括根目录和 `资料`。目录排行中，根目录为 35 B，`资料` 为 25 B；父目录占用已包含子目录，不能将这两行重复相加。大文件排行首项是 25 B 的 `资料/已知大小.bin`。命令退出时会自动清理临时目录。

仓库还提供可重复执行的完整冒烟脚本。它会在 `$TMPDIR`（未设置时使用 `/tmp`）创建临时目录，构建当前 CLI，扫描 `说明.txt` 和 `资料/已知大小.bin`，并核对摘要、目录排行、每个文件的路径与大小、标准错误输出，以及扫描前后源文件内容和修改时间是否一致，结束后自动清理：

```sh
bash scripts/smoke_scan.sh
```

脚本成功时会打印扫描结果和各项“通过：”提示，失败时会返回非零状态并保留清晰的断言信息。它只扫描脚本在临时目录中创建的文件，不读取或修改其他用户文件。

## 保存与比较扫描快照

### 保存快照文件并比较

以下示例以下载目录为例，请按需替换 `scan_dir`。快照输出目录由 `mktemp` 新建在下载目录之外，两个快照使用不同文件名，因此不会覆盖已有文件。先在同一个终端中运行第一段，修改扫描目录中的文件后，再运行第二段：

```sh
scan_dir="$HOME/Downloads"
report_dir=$(mktemp -d "$HOME/spacehound-snapshots.XXXXXX")
spacehound snapshot "$scan_dir" --output "$report_dir/baseline.snapshot"
```

```sh
spacehound snapshot "$scan_dir" --output "$report_dir/current.snapshot"
spacehound compare "$report_dir/baseline.snapshot" "$report_dir/current.snapshot"
```

比较结果会显示增长最多和缩减最多的目录，以及新增、删除、变大或变小的文件；大小变化项用正负变化量表示。此命令比较本地文件系统扫描快照中的路径和大小，不比较文件内容；仅修改时间变化不会列为文件变化。将输出文件保存在扫描目录外，可避免快照被计入后续扫描。

仓库附带一组目标扫描 JSON 示例，演示目标新增、移除，以及同一目标的轨道参数变化。每份 JSON 都包含 `captured_at` 和 `targets`；`targets` 中的每条记录包含稳定的 `id`、`name`，以及由 `semi_major_axis_km`、`eccentricity`、`inclination_deg` 和 `raan_deg` 组成的 `orbit`：

```json
{
  "captured_at": "2026-12-20T12:00:00Z",
  "targets": [
    {
      "id": "target-1001",
      "name": "星港一号",
      "orbit": {
        "semi_major_axis_km": 7000.0,
        "eccentricity": 0.001,
        "inclination_deg": 51.6,
        "raan_deg": 120.0
      }
    }
  ]
}
```

专用命令 `scan-diff` 按稳定 `id` 匹配两份目标扫描记录，并报告新增目标、移除目标以及保留目标中发生变化的轨道参数：

```sh
cargo run --locked -- scan-diff examples/scan_diff/before.json examples/scan_diff/after.json
cargo run --locked -- scan-diff examples/scan_diff/before.json examples/scan_diff/after.json --format json --output /tmp/spacehound-scan-diff.json
```

第一条命令在终端显示比较结果；第二条将 JSON 结果写入指定文件。它与 `compare` 不同：`scan-diff` 比较按稳定 ID 标识的目标及其轨道参数，`compare` 比较本地文件系统快照中的路径和大小。这里的目标 JSON 是单独提供的输入格式；这不表示内置 `scan` 会生成轨道目标记录。

### 按轨道范围筛选目标

`targets` 从目标扫描 JSON 中读取目标，并按轨道高度和倾角筛选。必须使用 `--input <文件.json>` 指定扫描记录；输入格式与上面的 `scan-diff` 相同。轨道高度读取 `orbit.altitude_km`；倾角优先读取 `orbit.inclination_deg`，缺少时使用同样以度为单位的 `orbit.inclination`。半长轴 `orbit.semi_major_axis_km` 不等于轨道高度，不会被当成高度，也不会在未指定参考天体时自动换算。

四个范围参数的单位和含义如下：

- `--min-altitude-km <千米>` 和 `--max-altitude-km <千米>` 按千米限制轨道高度。
- `--min-inclination-deg <度>` 和 `--max-inclination-deg <度>` 按度限制轨道倾角。

范围两端都包含目标值。省略某一端表示不设该端限制；省略全部范围时列出扫描记录中的所有目标。设置了对应范围、但目标缺少该轨道数值时，目标不会匹配；没有设置范围时，缺少的数值在表格中显示为 `-`。参数也接受不带单位后缀的别名 `--min-altitude`、`--max-altitude`、`--min-inclination` 和 `--max-inclination`。

直接查看整份记录：

```sh
spacehound targets --input examples/orbit_filter/targets.json
```

只列出高度 200–400 千米、倾角 30–60 度（均含边界）的目标：

```sh
spacehound targets --input examples/orbit_filter/targets.json \
  --min-altitude-km 200 --max-altitude-km 400 \
  --min-inclination-deg 30 --max-inclination-deg 60
```

这份合成记录包含 8 个目标：不加范围时全部保留，上述筛选匹配 4 个，包括上下边界；缺失高度、缺失轨道数值及超限目标不会进入组合筛选结果。原有磁盘 `scan` 命令和默认输出保持不变。

在仓库根目录运行以下示例和冒烟命令，可分别查看筛选报告，并用正式 `spacehound` CLI 验证默认列出、四个范围参数、边界匹配和反向范围错误：

```sh
cargo run --quiet --example orbit_filter
cargo run --locked --bin smoke_spacehound_orbit_filter
```

### 按地点和时间筛选过境窗口

`pass-windows` 从目标扫描 JSON 中读取预先计算的过境窗口，并按观测地点和时间范围列出匹配项。输入文件的顶层仍使用 `captured_at` 和 `targets`；每个目标可在 `pass_windows` 数组中提供窗口，`passes` 也作为兼容别名接受。窗口至少包含 `start`、`end`、`latitude_deg` 和 `longitude_deg`；可选的 `radius_km` 缺省为 `0` 千米，也可提供 `max_elevation_deg`。

下面的 JSON 是用于说明字段的脱敏合成数据，不代表实时轨道或实际观测目标：

```json
{
  "captured_at": "2026-12-22T00:00:00Z",
  "targets": [
    {
      "id": "target-tokyo-1",
      "name": "东京观测目标",
      "pass_windows": [
        {
          "start": "2026-12-22T00:30:00Z",
          "end": "2026-12-22T00:35:00Z",
          "latitude_deg": 35.0,
          "longitude_deg": 139.0,
          "radius_km": 120.0,
          "max_elevation_deg": 48.5
        }
      ]
    }
  ]
}
```

使用 `--latitude` 和 `--longitude` 传入观测地点（单位为度），使用 `--start` 和 `--end` 传入 UTC ISO 8601 时间。时间范围按闭区间重叠处理，窗口结束时间等于查询起点，或窗口开始时间等于查询终点时也会匹配；`--from` 和 `--to` 分别是 `--start` 和 `--end` 的别名。地点按地球表面距离与窗口中心匹配，距离不超过窗口的 `radius_km` 时视为命中；可选的 `--radius-km` 会覆盖输入窗口的半径。

```sh
spacehound pass-windows examples/pass_windows/targets.json \
  --latitude 35 --longitude 139 \
  --start 2026-12-22T00:00:00Z \
  --end 2026-12-22T02:00:00Z
```

输入文件也可以通过 `--input <文件.json>` 指定；`--target-id <ID>` 可将结果限制为一个目标。命令输出查询位置和时间，以及匹配窗口的目标、起止时间、峰值仰角和距离。没有匹配项时会显示“无匹配过境窗口”，不会把其他目标或其他时间范围的窗口当作结果。

此命令只筛选输入文件中已有的窗口，不会根据轨道参数计算新的过境预报，也不会自动刷新或校验窗口在现实中的有效性；输入数据是否及时、是否适用于实际目标和观测地点，由提供数据的上游负责。仓库中的 `examples/pass_calendar/targets.json` 是固定的合成样例，记录时间为 `2026-12-23T00:00:00Z`，其中窗口从 `2026-12-23T10:00:00Z` 延续到 `2026-12-24T00:05:00Z`；截至 `2026-12-27`，这些时间均已过去，不能当作未来预报使用。实际安排请换成包含所需日期窗口的最新输入数据。

窗口表示按地点和时间筛选出的几何过境，不代表目标一定肉眼可见。结果和日历事件不判断目标是否受太阳照射、是否处于地影，也不预测亮度、天气或建筑遮挡。

在仓库根目录运行离线示例可直接查看同一输入格式的筛选结果：

```sh
cargo run --quiet --example pass_windows
```

#### 查看过境观测方向指引

在同一条 `pass-windows` 命令后加上 `--pointing`，可查看每个命中窗口的起点、最高点、终点，以及从窗口起点每隔 60 秒的观测指引。每行包含 UTC 时间、中文方位名、方位角和仰角；不足一分钟的短窗口也保留起点、最高点、终点三种角色。最高点由输入轨迹计算，不是简单取窗口中点或某个整分钟点。

以下离线合成样例固定在赤道与本初子午线交点（纬度 `0°`、经度 `0°`），时间固定为 `2026-12-23`，不会随运行日期变化。Spacehound 本身不请求网络或在线星历；Cargo 首次构建可能联网下载依赖：

```sh
cargo run --locked --quiet --bin spacehound -- pass-windows \
  examples/pointing_guide/targets.json \
  --latitude 0 --longitude 0 \
  --start 2026-12-23T10:00:00Z \
  --end 2026-12-23T10:05:00Z \
  --target-id guide-long --pointing
```

方位角从真北 `0°` 起顺时针增加：东为 `90°`、南为 `180°`、西为 `270°`；仰角以地平线为 `0°`、天顶为 `90°`。天顶处水平方向未定义，不能把它当作“正北”。输出时间统一为 UTC（`Z`）；带数值时区偏移的输入会转换为 UTC，不使用运行电脑的本地时区。查询仍按窗口重叠筛选，指引展示完整命中窗口，不将窗口裁成查询区间。

方向输入是窗口中可选的 `track` 数组，每个采样点包含 `time` 和以千米为单位的 WGS84 地固坐标 `x_km`、`y_km`、`z_km`。采样时间必须严格递增并覆盖整个窗口；非瞬时窗口至少需要两个点。Spacehound 对这些已提供的轨迹点分段线性插值，再按观测地点（WGS84、海拔按 `0` 米）转换为方位角与仰角；它不传播轨道，不会从 `orbit` 中的高度、倾角或 `max_elevation_deg` 推测方向。旧窗口缺少轨迹时会明确提示无法计算方向，普通窗口查询和日历导出仍然可用。

`examples/pointing_guide/targets.json` 中的合成轨迹仅用于演示输入格式与指向计算，不是真实卫星轨道或实星预报。短窗口、缺少轨迹和日历导出的可复制命令见 `examples/pointing_guide/README.md`。

#### 导出到日历文件

在过境窗口查询命令后加上 `--ics <文件.ics>`，可将同一组筛选结果写成 iCalendar 2.0 文件。每个命中窗口对应一个日历事件，事件时间使用 UTC，摘要包含目标名称，描述中包含目标标识、查询位置和可用的峰值仰角；窗口含有效 `track` 时，还会列出起点、最高点和终点的方位角与仰角，缺少轨迹时会说明无法计算这些方向。输入时间带有数值时区偏移时，导出内容也会先转换为 UTC。

```sh
spacehound pass-windows examples/pass_calendar/targets.json \
  --latitude 35 --longitude 139 \
  --start 2026-12-23T10:00:00Z \
  --end 2026-12-23T12:10:00Z \
  --ics /tmp/spacehound-pass.ics
```

指定文件路径时，命令会原子写入该路径，并在终端提示日历文件位置。`--ics` 不带路径和 `--ics -` 都会把 iCalendar 文本写到标准输出，适合重定向到文件：

```sh
spacehound pass-windows examples/pass_calendar/targets.json \
  --latitude 35 --longitude 139 \
  --start 2026-12-23T10:00:00Z \
  --end 2026-12-23T12:10:00Z \
  --ics > /tmp/spacehound-pass.ics
```

导出的日历只包含当前查询命中的窗口，因此 `--target-id` 和 `--radius-km` 也会影响 `.ics` 内容。没有命中窗口时，命令仍会生成只有 `VCALENDAR` 外壳的合法文件，并提示“无匹配过境窗口”。`--ics` 与 `--pointing` 互斥，需要时分别执行两条命令；未指定这两项时，命令保持原有的中文表格输出。

`examples/pass_calendar/targets.json` 是离线合成样例。记录中的 `orbit` 保存目标的示例轨道元数据，`pass_windows`（以及兼容字段 `passes`）保存预先计算的窗口；其中的轨迹（若提供）同样是合成演示数据，不是真实卫星轨道或预报。该样例不请求网络、不调用在线星历服务，适合演示查询边界、目标筛选和日历导出。窗口的 `start`、`end` 使用 ISO 8601 时间，`latitude_deg` 和 `longitude_deg` 使用度，`radius_km` 使用千米。半径表示该窗口可覆盖的观测点距离，查询时可用 `--radius-km` 覆盖输入值。

拿到 `.ics` 文件后，可以在常见日历客户端中导入。Google 日历网页端从设置中的“导入和导出”选择“导入”，选取 `.ics` 文件和目标日历后确认。Apple 日历在“文件”菜单选择“导入”，选取文件并选择要加入的日历。Outlook 网页端从“添加日历”进入“从文件上传”，选择 `.ics` 文件和目标日历后导入。导入前应确认客户端显示的时区设置，因为事件的开始和结束时间已经按 UTC 写入文件。

可在仓库根目录查看该离线样例的命令说明：

```sh
cat examples/pass_calendar/README.md
```

### 日常比较目录占用变化

先为同一个扫描目录保存基线，之后再保存本次快照；具名快照保存在扫描目录旁的 Spacehound 隐藏目录中。比较前可列出该目录已保存的快照，变化清单写到扫描目录之外：

```sh
scan_dir="$HOME/Downloads"
report_dir="$HOME/spacehound-reports"
spacehound snapshot "$scan_dir" --name baseline
# 经过一段时间后，在同一个目录保存新快照
spacehound snapshot "$scan_dir" --name current
spacehound snapshots "$scan_dir"
mkdir -p "$report_dir"
spacehound compare baseline current --root "$scan_dir" --format csv --output "$report_dir/磁盘变化.csv"
```

`compare` 的 `--root` 必须是保存这两个具名快照时使用的扫描目录。命令会列出新增、删除和大小变化的文件；目录增长汇总已包含其子目录，不能把父目录和子目录的占用重复相加。

目录即使没有文件、大小变化为 `0 B`，新增和删除状态也会分别显示在增长目录和缩减目录中。可用仓库提供的实跑脚本验证两次真实扫描、具名快照和差异结果；它会在 `$TMPDIR` 下创建隔离样例，核对空目录增删、文件增删及文件大小变化，并在结束时清理样例：

```sh
bash scripts/smoke_current_head_ci_recovery.sh
```

脚本默认构建当前源码；若已构建，可通过 `--binary <spacehound>` 指定可执行文件。实跑失败时先检查命令输出和退出码，确认临时目录可写且文件系统扫描完整；需要重试时重新运行脚本，它会创建并清理新的隔离样例。手动排查时，`snapshot` 的扫描目录是位置参数：两次快照都对同一目录运行，再将该目录传给 `compare --root`。对真实数据，保留已有历史基线，不要为排查而覆盖重建。不要把扫描不完整造成的缺失路径当作删除。

### 快速演示

在仓库根目录运行以下命令。示例先扫描并保存基线，再修改现有文件、删除旧文件并新增文件，随后再次扫描同一目录。最后先查看按增长量排列的目录比较结果，再导出按文件变化量绝对值从大到小排列的 CSV 清单：

```sh
cargo install --path . --locked
demo_dir=$(mktemp -d)
mkdir -p "$demo_dir/data/日志" "$demo_dir/data/归档"
dd if=/dev/zero of="$demo_dir/data/日志/应用.log" bs=1048576 count=1
dd if=/dev/zero of="$demo_dir/data/归档/旧文件.bin" bs=1048576 count=2
spacehound snapshot "$demo_dir/data" --name before

dd if=/dev/zero bs=1048576 count=4 >> "$demo_dir/data/日志/应用.log"
rm "$demo_dir/data/归档/旧文件.bin"
mkdir -p "$demo_dir/data/缓存/构建"
dd if=/dev/zero of="$demo_dir/data/缓存/构建/新包.bin" bs=1048576 count=8
spacehound snapshot "$demo_dir/data" --name current

spacehound snapshots "$demo_dir/data"
spacehound compare before current --root "$demo_dir/data"
spacehound compare before current --root "$demo_dir/data" --format csv --output "$demo_dir/changes.csv"
```

`dd` 命令创建 1 MiB 和 2 MiB 的基线文件；第二次扫描前，日志增加 4 MiB，旧文件被删除，并新增 8 MiB 文件。因此总占用从 3 MiB 增至 13 MiB，净增 10 MiB。`snapshot --name` 会扫描指定目录并保存具名快照，两个快照都对应同一个扫描根目录。比较表先列出增长最多的目录，再列出缩减目录；CSV 则列出新增、删除和大小变化的文件，并按变化量绝对值从大到小排列。CSV 写在扫描目录之外，不会被计入扫描结果。

```sh
spacehound compare before current --root "$demo_dir/data" --format json
```

`--root` 指定保存具名快照的扫描目录；此时 `compare` 的前两个参数分别是较早和较新的快照名称。完成演示后，可删除临时目录：

```sh
rm -rf "$demo_dir"
```

`--format` 支持 `table`、`json` 和 `csv`；省略时默认显示表格。指定 `--format` 而不指定 `--output` 时，所选格式输出到终端；两者都指定时，所选格式写入文件。仅指定 `--output` 而省略 `--format` 时，表格仍显示在终端，文件中导出 CSV。网页中的大文件和文件年龄清单提供 CSV 下载；重复文件清单提供 CSV 和 Markdown 下载；快照比较提供 CSV 和 JSON 变化清单。

可用以下端到端脚本验证具名快照保存、列表以及目录增减。脚本会在 `$TMPDIR` 创建真实临时文件，运行两次扫描并核对 CLI 中的目录变化：

```sh
bash scripts/smoke_scan_snapshot_diff.sh
```

为目录保存具名快照。快照存放在扫描目录旁的 Spacehound 隐藏目录中：

```sh
cargo run -- snapshot ~/Downloads --name baseline
```

过几天再次扫描并保存新快照：

```sh
cargo run -- snapshot ~/Downloads --name current
```

列出该扫描目录的快照：

```sh
cargo run -- snapshots ~/Downloads
```

按名称比较两次已保存的扫描，并将文件变化清单导出为 CSV：

```sh
cargo run -- compare baseline current --root ~/Downloads --format csv --output 磁盘变化.csv
```

具名快照名称以字母或数字开头，只能包含字母、数字、下划线和连字符。也可使用 `snapshots` 命令显示的完整路径比较快照文件。

若要比较较早的具名快照与当前目录状态，可将 `compare` 的第二个参数改为扫描目录；程序会先扫描该目录再比较：

```sh
cargo run -- compare "/快照保存命令输出的完整路径/baseline.snapshot" ~/Downloads
```

比较结果按空间变化列出增长和缩减最多的目录，并展示新增、删除及大小变化的文件。文件列表默认按变化绝对值从大到小排列；点击“变化字节”可切换升序或降序，新增和删除文件分别按新增大小、删除前大小计算变化值。对无法完整读取的目录会显示扫描状态，避免将其中未读到的文件当作已删除。

### 比较两个目录

无需先保存快照，即可递归比较两个目录：

```sh
spacehound compare-dirs <基准目录> <待比较目录>
```

可用 `--status <状态>` 筛选结果：`all`（全部，默认）、`added`（新增）、`removed`（移除）、`changed`（内容变化）、`metadata-only`（仅元数据变化）或 `unreadable`（无法读取）。例如，只导出内容变化项为 JSON：

```sh
spacehound compare-dirs ./before ./after --status changed --format json --output ./directory-changes.json
```

比较过程只读取两个源目录，不会修改、移动或删除其中的文件；目录中的符号链接不会被跟随，无法完整读取的子目录会列入 `unreadable` 并抑制其下方的不确定变化。导出文件写入单独指定的位置，且必须位于两个目录之外。

### 与具名基线比较本次扫描

下面的实测从仓库根目录构建 release 版程序，在临时目录中创建 1 MiB 日志和 2 MiB 旧文件，先保存具名基线，再将日志扩到 5 MiB、删除旧文件并新增 8 MiB 文件。比较结果的净增长应为 10 MiB：日志增长 4 MiB，新包增加 8 MiB，旧文件减少 2 MiB。

```sh
cargo build --release
spacehound_bin="${CARGO_TARGET_DIR:-target}/release/spacehound"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
demo_dir="$tmp/数据"
mkdir -p "$demo_dir/日志" "$demo_dir/归档"
dd if=/dev/zero of="$demo_dir/日志/应用.log" bs=1048576 count=1
dd if=/dev/zero of="$demo_dir/归档/旧文件.bin" bs=1048576 count=2
"$spacehound_bin" snapshot "$demo_dir" --name baseline
baseline_snapshot=$(find "$tmp" -type f -name baseline.snapshot -print -quit)

dd if=/dev/zero bs=1048576 count=4 >> "$demo_dir/日志/应用.log"
rm "$demo_dir/归档/旧文件.bin"
mkdir -p "$demo_dir/缓存/构建"
dd if=/dev/zero of="$demo_dir/缓存/构建/新包.bin" bs=1048576 count=8
"$spacehound_bin" compare "$baseline_snapshot" "$demo_dir"

"$spacehound_bin" web "$demo_dir"
```

命令行输出应显示总占用从 3 MiB 增至 13 MiB，净增 10 MiB。网页地址显示在终端中。在“快照比较”区块中，将“之前”选择为具名快照 `baseline`，将“当前”选择为“本次扫描”，然后比较。结果会显示增长目录和缩减目录。点击目录链接可跳到本次扫描中的对应位置；点击“变化详情”查看目录的直接子项，再逐级使用“展开变化”检查子目录贡献，并通过“返回增长结果”回到比较结果。父目录总量已经包含子目录，占用不能将父子目录行重复相加。若有目录无法完整读取，受影响位置的缺失文件不会被当作已删除。

也可从仓库根目录运行一键冒烟脚本。它会自动构建 debug 版程序，在临时目录执行两次真实扫描并保存为具名快照，再通过 CLI 比较并回读 JSON，验证新增、删除和大小变化文件及排序；运行结束后自动清理临时目录。需要 Bash、Cargo 和 Python 3：

```sh
bash scripts/smoke_scan_diff.sh
```

如需复用已有的 Spacehound 可执行文件，可用 `--binary` 指定路径：

```sh
bash scripts/smoke_scan_diff.sh --binary target/release/spacehound
```

也可运行专门的快照比较冒烟脚本，在真实临时文件上验证新增、删除和大小变化，并核对 CSV 变化清单。省略 `--binary` 时，脚本会自动构建 debug 版本：

```sh
python3 scripts/smoke_snapshot_compare.py
```

删除不再需要的快照：

```sh
cargo run -- snapshot-delete ~/Downloads baseline
```

## 扫描与空间浏览

### 最小扫描流程

先选择一个已存在、且你有权读取的目录。以下以下载目录为例；如果实际位置不同，请替换 `scan_dir`。路径使用引号包裹，以兼容空格和中文名称：

```sh
scan_dir="$HOME/Downloads"
spacehound scan "$scan_dir"
```

扫描本身只读取目录和文件，不会删除或移动内容。需要保留本次结果时，将快照保存到扫描目录之外，并先创建可写的输出目录：

```sh
report_dir="$HOME/spacehound-reports"
mkdir -p "$report_dir"
spacehound scan "$scan_dir" --output "$report_dir/baseline.snapshot"
```

示例中的报告目录与下载目录并列；若改为扫描整个主目录，必须另选主目录之外的输出位置。`--output` 使用 `.json` 扩展名时保存 JSON 快照，其他扩展名保存 Spacehound 快照；它不是 CSV 或 Markdown 报告。无法读取的目录会标记为未完整扫描，此时统计可能不完整，应先修复访问问题再重扫，不能据此判断文件已删除。遇到失败时参见[故障恢复](#故障恢复)。

### 保存并重新查看扫描报告

扫描时可将结果保存为 JSON 报告，之后通过 `report` 命令重新查看，不必重新扫描目录。报告包含目录占用、文件类型汇总和最大文件，可将 JSON 文件分享给他人查看。请将示例中的目标目录替换为实际存在的目录：

```sh
spacehound scan ./目标目录 --save-report ./扫描报告.json
spacehound report ./扫描报告.json
```

在仓库根目录运行以下冒烟脚本，可用真实 CLI 在临时目录扫描、保存 JSON 报告并重新读取；脚本会核对目录、文件类型和最大文件统计，结束后自动清理临时文件，不会读取个人数据：

```sh
bash scripts/smoke_scan_report.sh
```

### 使用 Cargo 扫描

扫描目录并查看总占用、目录排行、文件类型和大文件。位置参数形式同样可用：

```sh
cargo run --locked -- scan --path ~/Downloads
cargo run --locked -- scan ~/Downloads
cargo run --locked -- scan ~/Downloads --files
```

输出先给出扫描根目录、总占用、文件数和目录数，再按逻辑大小从大到小分别列出最多 10 个目录和 10 个文件的完整路径，并列出目录实际分配空间排行。增加 `--files` 可查看按扩展名分组的完整文件清单。目录统计包含扫描根目录。逻辑大小按普通文件的文件长度计算；父目录已包含子目录占用，不要将父子目录行重复相加。扫描只读取文件，不会清理或移动内容。

给 `--files` 增加 `--sort-by` 可调整文件清单顺序：`size` 按逻辑大小从大到小排列，`modified` 按最后修改时间从新到旧排列，`path` 按完整路径升序排列。大小或修改时间相同时，按完整路径升序排列。`--limit N` 将清单限制为前 N 个文件，省略时显示全部文件，指定为 `0` 时不显示文件行。`--sort-by` 和 `--limit` 必须与 `--files` 一起使用，并且只支持默认的表格输出。排序和数量限制只作用于 `--files` 文件清单，不改变目录排行、扫描摘要或其他输出；不指定这些选项时，原有默认输出和文件顺序保持不变。例如：

```sh
cargo run --locked -- scan examples/ranked_targets --files --sort-by size --limit 2
cargo run --locked -- scan examples/ranked_targets --files --sort-by modified --limit 2
cargo run --locked -- scan examples/ranked_targets --files --sort-by path --limit 2
```

在仓库根目录运行以下冒烟命令，可验证 CLI 帮助中的相关参数，以及 `size` 降序时前 2 个样例目标文件的输出；当前脚本不覆盖 `modified`、`path` 或并列排序：

```sh
cargo run --locked --bin smoke_spacehound_ranked_targets
```

目录实际分配空间按各目录扫描子树中的文件系统身份去重，同一硬链接对象在一个子树中只计一次；根目录汇总会跨子目录去重。若同一对象的硬链接分别位于兄弟目录中，这些兄弟目录各自的统计都可能包含该对象的分配空间，因此不要将目录排行各行相加。系统硬链接数可能包含扫描范围外的路径，但不因此重复计入扫描子树的统计。目录无法完整读取，或平台、文件系统未提供分配大小或文件身份时，受影响的分配空间显示为“不可用”。此数值是系统报告的分配空间，不是删除单个硬链接路径后可回收空间的预测。

### 全量空间报告（冷启动）

无需先保存快照或积累历史数据；首次运行即可生成当前目录的文件清单、目录占用、类型统计和重复文件信息。以下示例将 JSON 报告写到扫描目录之外：

```sh
cargo run -- scan ./fixtures/spacehound-smoke --group-by extension --duplicates --output /tmp/spacehound-report.json
```

指定 `--group-by` 或 `--duplicates` 中任一选项都会生成完整报告，报告固定包含重复组和可释放空间估算；未指定 `--group-by` 时按大小分组。`--output` 的 `.json` 或 `.csv` 扩展名决定报告格式，省略 `--output` 时 JSON 输出到终端；完整报告模式下，带其他扩展名或没有扩展名的输出路径都会报错，且该模式不能与 `--format`、`--export`、`--files` 或修改时间筛选选项组合。普通扫描未指定这两个报告选项时，`--output` 仍保存快照，`.json` 扩展名生成 JSON 快照，其他扩展名沿用二进制快照格式。扫描目录或其中的文件不会因生成报告而被删除、移动或覆盖；重复运行命令只会重新读取当前目录并生成报告。输出路径必须位于扫描目录之外，避免报告在后续运行时成为扫描输入。

也可启动本地网页工作台查看相同目录的空间分布、文件类型和重复组：

```sh
cargo run -- web ./fixtures/spacehound-smoke
```

网页工作台默认只在本机 `127.0.0.1:7878` 提供结果，并支持下载完整报告的 JSON 或 CSV。网页完整报告默认按目录排列，也可切换为按扩展名或文件大小；命令行完整报告默认按大小排列。命令行 JSON 报告包含 `root`、`total_bytes`、`files`、`directories`、`incomplete_directories`、`dir_sizes`、`allocated_dir_sizes`、`type_stats`、`largest_files` 和 `duplicate_groups`：文件记录给出完整路径、目录、扩展名、逻辑大小、可用时的已分配大小及 Unix 修改时间；目录统计分别列出逻辑占用和已分配空间；类型统计按扩展名汇总文件数与字节数；未完整扫描的目录会单独列出。重复组记录单个文件大小、组内重复占用、估算可释放空间、文件路径和文件身份信息，估算会考虑扫描到的硬链接关系。

CSV 使用带 BOM 的 UTF-8 编码，共 17 列：`record_type`、`root`、`path`、`directory`、`extension`、`file_count`、`total_bytes`、`total_files`、`total_directories`、`size_bytes`、`allocated_size_bytes`、`modified_unix_seconds`、`group_by`、`group_index`、`duplicate_bytes`、`reclaimable_bytes` 和 `hardlink_relation`。`record_type` 标明 `report`、`directory`、`type`、`largest_file`、`duplicate_group`、`duplicate_file` 或 `file` 行；每类记录只填写适用字段。平台未提供已分配大小时 `allocated_size_bytes` 留空，非重复文件记录的重复信息列留空。报告仅用于检查与筛选，重复文件分析不会删除或移动文件。

### 按修改时间筛选归档候选

冷启动时无需先积累历史扫描或创建快照；`scan` 会直接读取当前文件的最后修改时间并筛选候选项。修改时间不等于最后使用时间，结果只是供人工检查的线索，不代表文件可以安全删除。

`--modified-after` 和 `--modified-before` 接受 `YYYY-MM-DD` 日历日期或整数天数格式的 `Nd`，两项可以组合使用。日历日期按整日筛选；例如，`--modified-before 2023-01-01` 包含 2023 年 1 月 1 日当天及更早修改的文件。`--modified-before 365d` 则筛选修改时间早于扫描时刻往前 365 天的文件。示例将候选清单写到扫描目录之外：

```sh
spacehound scan ~/Downloads --modified-before 2023-01-01 --format csv --export ~/Desktop/归档候选.csv
spacehound scan ~/Downloads --modified-before 365d --format markdown --export ~/Desktop/长期未修改候选.md
spacehound scan ~/Downloads --modified-after 730d --modified-before 365d --format csv --export ~/Desktop/时间范围候选.csv
```

`--export` 用于写出候选清单；默认表格输出模式下，`--output` 用于保存扫描快照。示例显式使用 `--export`，避免与快照路径混淆。CSV 适合在表格软件中筛选，Markdown 适合嵌入文档。网页工作台的文件年龄视图也支持按起止修改日期、目录和大小筛选，并可下载当前结果 CSV。筛选与导出只读取文件和元数据，不会移动或删除内容；修改时间可能被复制、解压或同步操作改变，因此不要仅凭日期决定清理。

#### 复制即跑验证

想在不使用个人数据的情况下验证归档候选筛选和两种导出格式，可在仓库根目录运行：

```sh
bash scripts/smoke_archive_candidates.sh
```

脚本会在临时目录创建约 60 天、45 天和 5 天前修改的文件，使用 `--modified-before 30d` 分别导出 CSV 和 Markdown，确认前两个旧文件进入清单、最近文件被排除，并核对扫描前后的内容、大小和修改时间未改变；结束时会自动清理临时目录。脚本依赖 Bash 以及 GNU `touch -d`、`find -printf`、`stat -c` 和 `sha256sum`，更适合 Linux/GNU 环境；成功退出即表示这条筛选与导出路径通过。

也可以直接用 Cargo 运行程序。导出文件应放在扫描目录之外：

```sh
cargo run --locked --quiet --bin spacehound -- scan ~/Downloads --modified-before 30d --format csv --export ~/Desktop/归档候选.csv
cargo run --locked --quiet --bin spacehound -- scan ~/Downloads --modified-before 30d --format markdown --export ~/Desktop/归档候选.md
```

修改代码或准备提交前，在仓库根目录运行项目的完整测试套件：

```sh
cargo test --all --locked
```

删除前先逐项核对完整路径、文件用途和内容，排除仍被应用、项目、同步工具或备份流程需要的文件。将确认要清理的文件复制到扫描目录之外、最好位于独立磁盘或备份位置；检查副本可读取且内容完整，并尝试恢复到另一个临时位置。保留原件和候选清单，直到确认备份可恢复；之后如仍决定清理，再通过系统文件管理器手动删除选定文件。Spacehound 不执行这一步。

### 目录占用层级报告与全局排行

`directory-usage` 默认按层级汇总目录占用，可限制报告深度，并按同级目录大小或路径排列。使用 `--limit N`（简写 `-n N`，也可写 `--top N`）时，改为对所有层级的目录按累计总大小从大到小全局排行；大小相同时按路径升序排列，结果最多 N 行，扫描根目录也计为一行。此模式下 `--depth` 和 `--sort-by` 不生效。父目录统计包含其子目录，不要将父子目录行重复相加。默认在终端查看报告：

```sh
spacehound directory-usage ~/Downloads
spacehound directory-usage ~/Downloads --depth 2 --sort-by size
spacehound directory-usage ~/Downloads --depth 3 --sort-by path
spacehound directory-usage ~/Downloads --limit 10
```

排行上限同样作用于终端输出和导出的报告；上限为 `0` 时不显示目录行。不指定上限时保留完整的层级视图。使用 `--format` 选择 CSV 或 Markdown，并通过 `--output` 保存报告：

```sh
spacehound directory-usage ~/Downloads --depth 3 --sort-by size --format csv --output 目录占用.csv
spacehound directory-usage ~/Downloads --depth 3 --sort-by path --format markdown --output 目录占用.md
spacehound directory-usage ~/Downloads --top 10 --format csv --output 占用排行.csv
```

CSV 适合在表格软件中筛选和整理，Markdown 适合嵌入文档或代码仓库。网页工作台的“目录占用”页面也可以设置排行上限；页面及其 CSV、Markdown 下载会采用相同的全局排行。扫描只读取文件，不会删除或移动内容。

需要同时核对目录和大文件时，可用 `--cleaning-manifest` 导出统一清单。默认目录与文件排行各取前 10 项；指定 `--limit N` 后，两类排行都最多导出 N 项。清单按输出文件扩展名选择格式：`.md` 或 `.markdown` 导出 Markdown，其它扩展名导出 CSV。目录大小是包含子目录的累计值，文件大小是逻辑大小；父目录、子目录和文件可能表示重叠内容，不能直接相加。清单仅供人工检查，输出文件必须保存在扫描目录之外：

```sh
spacehound directory-usage ~/Downloads --cleaning-manifest ~/Desktop/空间清理候选.csv
spacehound directory-usage ~/Downloads --limit 20 --cleaning-manifest ~/Desktop/空间清理候选.md
```

网页工作台的“目录占用”入口也会显示前 10 个目录和文件排行：目录排行可下载带路径及累计大小的 CSV 或 Markdown 报告；最大文件排行可下载带完整路径及逻辑大小的 CSV 或 Markdown 清理清单。网页导出与 CLI 清单一样只供核对，不会删除或移动文件。可在仓库根目录用真实临时文件验证目录排行、大文件排行和清单内容：

```sh
bash scripts/smoke_directory_usage_ranking.sh
```

### 文件类型报告与 CSV 导出

`types` 递归汇总文件数量、逻辑大小及占比，默认显示扩展名汇总、常见类别和直属目录分布。`--files` 展开全部文件清单，`--extension` 只查看指定扩展名及其完整清单。以下命令在仓库根目录依次运行，展示一次扫描、按占用排序的扩展名排行，以及 `.mp4` 组的完整文件清单。`types` 命令会各自重新扫描目录。首次运行时 Cargo 会下载依赖并编译程序：

```sh
cargo run --locked -- scan examples/filetypes
cargo run --locked -- types examples/filetypes --sort size
cargo run --locked -- types examples/filetypes --extension MP4
cargo run --locked -- types examples/filetypes --extension '[无扩展名]'
```

路径也可写成 `--path examples/filetypes`。`--format table|csv` 选择终端输出格式，`--sort size|extension` 分别按占用或扩展名排序；`--files` 展开所有扩展名的文件清单，`--extension` 则仅查看指定扩展名及其清单。扩展名筛选不区分大小写，可省略前导点，也支持 `.tar.gz` 和 `[无扩展名]`。分类只依据文件名扩展名，不读取内容猜测格式；`.JPG` 归一化为 `.jpg`，无扩展名记为 `[无扩展名]`。扩展名默认按占用降序排列，组内文件按大小降序、路径升序排列。CLI 中每个扩展名的占比等于该组逻辑字节数除以本次扫描所有文件的逻辑字节总数。`--extension` 只筛选显示内容，不改变这个分母。

一键导出汇总及对应的完整文件清单：

```sh
cargo run --locked -- types examples/filetypes --files-export ./文件类型报告.csv
```

`--files-export` 可独立使用，也可加 `--extension .mp4` 只导出该组。CSV 包含“汇总”和“文件”两种行，列为“统计行、扫描范围、扩展名、文件数、占用字节、占比、文件路径”；文件行给出完整路径。汇总行与文件行表示同一批文件，不要将两者占用重复相加。

仅需扩展名汇总 CSV 时，可用 `--format csv` 输出到终端，或配合 `--export ./类型汇总.csv` 保存。加上 `--files` 或 `--extension` 后，`--format csv` 和 `--export` 会输出包含汇总及文件行的 CSV。默认表格模式不带这些明细参数时，`--export ./类型占用表.csv` 仍导出“类型总计、扩展名、目录分布”三种统计行。

CSV 使用带 BOM 的 UTF-8 编码，可直接用表格软件打开。导出文件必须位于扫描目录之外；上述 `文件类型报告.csv` 位于仓库根目录，扫描目录是 `examples/filetypes`。

网页中可在“按扩展名占用”区块按文件类别、文件名或路径片段、扩展名、目录和最小逻辑文件大小（字节）筛选汇总。路径片段保持大小写不敏感的任意路径包含匹配，目录筛选包含指定目录及其子目录；扩展名筛选不区分大小写，可输入 `.mp4` 或 `mp4`；无扩展名文件可用 `[无扩展名]` 筛选。没有匹配文件时，页面会显示“没有符合筛选条件的文件。”下方“文件类型占用”区块会使用相同的筛选结果。顶部显示的筛选结果总占用占全部扫描空间比例，以完整扫描的逻辑总大小为基数；扩展名表按占用从大到小排列，其占比、类别及类别内扩展名的占比则以筛选结果逻辑总大小为基数。展开类别可查看目录分布和最多 10 个较大的文件，再展开扩展名即可查看该扩展名的完整文件清单。点击“下载当前结果 CSV”导出筛选后的扩展名汇总，点击“下载文件清单 CSV”导出筛选结果的汇总及文件行；CSV 占比也以筛选结果逻辑总大小为基数。

文件类型统计以扫描到的普通文件路径为单位，使用逻辑大小而非实际磁盘分配空间。同一文件的多个硬链接路径会分别计数并累加逻辑大小，不按文件身份去重；扫描不会跟随目录内的符号链接，符号链接本身也不计为普通文件。若扫描根路径本身是符号链接，则会先解析其目标目录。

在仓库根目录一键验证报告和 CSV 导出（需要 Bash、Cargo 和 Python 3 标准库）：

```sh
bash scripts/smoke_file_type_report.sh
```

脚本自动编译程序、创建临时样例，并核对 CLI 扫描、分类汇总、文件清单及 CSV 导出。网页 CSV 的 HTTP 路由由 `tests/web_smoke.rs` 集成测试覆盖。脚本在退出时清理临时目录。

同时验证 CLI 扩展名筛选、排序与 CSV 导出，以及真实浏览器中的扩展名/路径/大小筛选、明细排序和 CSV 下载，可运行以下冒烟脚本。它需要 Bash、Cargo、Python 3、Python Playwright 包及 Playwright 对应版本的 Chromium。若尚未安装 Python 浏览器依赖，可先运行：

```sh
python3 -m pip install playwright
python3 -m playwright install chromium
bash scripts/smoke_extension_usage.sh
```

`scripts/smoke_extension_usage.sh` 在 `$TMPDIR`（未设置时使用 `/tmp`）中隔离构建程序，创建真实临时文件，并在结束前确认源文件 SHA-256、大小和修改时间均未变化；临时文件和构建产物会自动清理。该脚本还会调用 `scripts/smoke_filetype_usage.py`，用无头 Chromium 检查类型展开、路径与大小筛选、CSV 下载及浏览器错误。也可直接运行 Python 脚本执行 CLI 和浏览器检查；如需保留网页展开截图，将其保存到指定路径：

```sh
python3 scripts/smoke_filetype_usage.py
python3 scripts/smoke_filetype_usage.py --截图 ./文件类型展开.png
```

官方历史失败运行在 `scripts/smoke_filetype_usage.py` 读取下载 CSV 的“统计行”列时抛出 `KeyError`。当时网页“下载文件清单 CSV”指向通用 `/type-files.csv` 路由，返回表头缺少该列。专用 `/types-files.csv` 路由及网页入口修复已包含在本任务基线中，按当前筛选条件生成扩展名汇总行和文件行。运行 `bash scripts/smoke_extension_usage.sh` 可验证真实 CLI 扫描、网页筛选及 CSV 下载。[官方失败日志](https://github.com/zhyzx35607/spacehound/actions/runs/50054664430/job/154309663797)

本次补充独立的文件类型用量恢复回归脚本，在 `$TMPDIR` 中创建简体中文路径的真实文件，通过 `types` CLI 重新扫描，并严格核对 CSV 的 UTF-8 BOM、扫描范围、扩展名、文件数、逻辑字节数及占比。本次也修复了脚本保留原始临时路径导致扫描范围误判的问题，在构建和扫描前规范化 `$TMPDIR`，支持符号链接、含 `..` 的路径和相对路径。构建产物和样例会自动清理。可单独复现：

```sh
bash scripts/smoke_file_type_usage_ci_recovery.sh
```

预期扫描到 4 个文件、共 125 字节，其中大小写不同的 `.MP4` 和 `.mp4` 合并为 2 个文件、100 字节、80.00%，`.txt` 为 1 个文件、20 字节、16.00%，无扩展名为 1 个文件、5 字节、4.00%。全部匹配时输出“通过：真实临时目录扫描的扩展名、文件数、逻辑字节数和占比均符合预期”。CI 在原有文件类型用量实跑之后运行这一独立回归。

### 浏览目录树

查看按占用从大到小排列的目录树：

```sh
cargo run -- treemap ~/Downloads
```

### 按大小筛选并导出大文件清理清单

`large-files` 递归扫描指定目录，并按文件逻辑大小筛选。`--min-size` 的单位是字节，文件大小达到或超过阈值时会列入结果；例如 `104857600` 字节等于 100 MiB。默认按逻辑大小从大到小排序（`--sort-by size`），并最多显示或导出前 10 个结果；用 `--limit N` 可更改这个上限，且同时适用于终端结果和导出清单。`--sort-by allocated` 按实际分配空间从大到小排序（未知值排在末尾，CLI 仅 Unix 支持）；`--sort-by directory` 先按父目录路径、再按完整文件路径升序排列。可选用 `--directory` 限定扫描目录下的子目录、用 `--type` 限定扩展名。以下示例筛选“电影”目录下至少 100 MiB 的 MP4 文件：

```sh
cargo run --locked -- large-files ~/Videos --min-size 104857600 --directory 电影 --type .mp4 --sort-by size --output 大文件清单.csv
```

将输出文件扩展名设为 `.md` 或 `.markdown` 可导出 Markdown；其他扩展名导出 CSV。`--output` 生成的是供人工审核的清理候选清单，不会执行删除或移动。将清单写到扫描目录之外：

```sh
cargo run --locked -- large-files ~/Videos --min-size 104857600 --directory 电影 --type .mp4 --sort-by size --output 大文件清单.md
```

扩展名不区分大小写，可写成 `.mp4` 或 `mp4`；目录可使用扫描目录下的相对路径或完整路径。省略 `--output` 时，符合条件的文件会显示在终端。CLI 只生成报告或清单，不会删除或移动文件。

可使用以下端到端冒烟脚本，在临时目录中创建真实文件并验证阈值筛选、大小降序及 CSV/Markdown 清单内容；脚本不会修改或删除扫描文件：

```sh
bash scripts/smoke_large_file_report.sh
```

最大文件排行也提供独立的 Python 冒烟验证，使用临时真实文件通过正式 CLI 核对大小降序、`--limit` 数量和 CSV 完整路径：

```sh
python3 scripts/smoke_largest_files.py
```

也可在网页中筛选并导出 CSV 或 Markdown 清单：

```sh
cargo run --locked -- web ~/Videos
```

打开终端显示的本机网页地址，在“大文件筛选”中查看页面标明的扫描范围，选择大小依据，输入最小大小（字节），并可进一步按目录、文件类型和路径筛选。网页默认展示前 10 个匹配结果，可调整显示上限（设为 0 时不显示结果）；此上限独立于 CLI 的 `--limit`。结果可按所选大小依据从高到低排序，实际占用未知的文件排在末尾，也可按目录和路径排序。计数会显示当前显示数、总文件数和已勾选数。筛选后点击“勾选筛选结果”可勾选当前显示项，也可逐项选择；可导出当前显示项 CSV，或点击“导出所选 CSV 清单”或“导出所选 Markdown 清单”导出勾选项目。两种清单均保留完整文件路径和逻辑大小（字节），供人工核对；导出不会删除或移动文件。

### 筛选长期未修改的大文件

`stale-large-files` 递归扫描指定目录，筛选逻辑大小不小于 `--min-size` 字节、且最后修改时间早于指定天数截止点的文件。`--min-age-days` 按距当前扫描时刻的整天数计算，使用最后修改时间而非创建时间；修改时间必须严格早于截止点才会匹配。示例列出 `~/Downloads` 中至少 100 MiB 且超过 365 天未修改的文件：

```sh
cargo run -- stale-large-files ~/Downloads --min-size 104857600 --min-age-days 365
```

也可在安装后运行 `spacehound stale-large-files <路径> --min-size <字节> --min-age-days <天>`。最小大小按文件逻辑大小筛选；结果显示逻辑大小、系统报告的分配大小、最后修改时间和路径，并按分配大小从大到小排序，分配大小未知的文件排在末尾，大小相同时按路径升序排列。分配大小只作为潜在回收空间参考，不等于删除后实际释放量；硬链接、共享块、压缩、快照及写时复制等因素都可能影响实际结果。该命令只生成终端报告，不提供删除选项，也不会删除或移动文件。

### 查看文件实际分配空间

文件逻辑大小是文件长度；实际分配空间是操作系统和文件系统报告的已分配块或分配大小。稀疏文件、压缩文件，以及支持去重或写时复制的文件系统，都可能使两者差异很大。下面的 Linux/macOS 示例创建逻辑大小为 1 GiB 的稀疏文件，以及写入 8 MiB 随机数据的普通文件，并按实际分配空间查看结果：

```sh
tmp=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-allocated-size.XXXXXX")
trap 'find "$tmp" -depth -delete' EXIT
demo_dir="$tmp/数据"
mkdir "$demo_dir"
truncate -s 1073741824 "$demo_dir/稀疏文件.bin"
dd if=/dev/urandom of="$demo_dir/普通文件.bin" bs=1048576 count=8
cargo run -- large-files "$demo_dir" --sort-by allocated
```

列表按文件系统报告的实际分配空间从大到小排序。常见文件系统上，1 GiB 稀疏文件通常只占少量空间，写入数据的 8 MiB 文件通常占用接近 8 MiB；实际结果和分配粒度因文件系统而异。示例目录会在当前 shell 退出时自动清理。

Unix（包括 Linux 和 macOS）扫描时以系统报告的块数乘以 512 字节取得分配空间；Windows 扫描时读取系统提供的分配大小。网页工作台“大文件筛选”可在这些平台上切换逻辑大小和实际占用，并按所选大小从高到低排序；平台或文件系统未提供该元数据时会显示“不可用”。实际占用筛选的最小值为 0 时仍显示未知文件，设为正数时会排除未知文件。CLI 的 `large-files --sort-by allocated` 排序仅支持 Unix；Windows 虽可读取分配大小，但该 CLI 排序选项会报告不支持。

分配空间是系统报告值，不等于删除后实际可回收的磁盘空间；硬链接、共享块、压缩、快照和写时复制等都会影响删除后释放的空间，不能仅凭此值估算某个文件删除后会释放多少空间。

如需在 Linux 上验证 CLI 排序与网页筛选，请在仓库根目录执行以下命令。冒烟脚本仅支持 Linux，需要 Rust/Cargo、GNU `stat`、Python 3（含 `venv` 和已安装的 Playwright 包），以及与该 Playwright 版本匹配、已缓存的 Chromium。命令会将临时虚拟环境、构建产物和截图放在 `$TMPDIR`（未设置时使用 `/tmp`），并复用现有的 Playwright 浏览器缓存；不会下载或安装浏览器。

```sh
(
set -eu
tmp=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-allocated-size.XXXXXX")
trap 'find "$tmp" -depth -delete' EXIT
tmp=$(cd "$tmp" && pwd -P)
python3 -m venv --system-site-packages "$tmp/venv"
export CARGO_TARGET_DIR="$tmp/cargo-target"
cargo build --release --locked --bin spacehound
"$tmp/venv/bin/python" scripts/smoke_allocated_size.py \
  --binary "$CARGO_TARGET_DIR/release/spacehound" \
  --screenshot "$tmp/allocated-size.png"
)
```

### 空目录检查与删除

`empty-folders` 会递归检查指定目录下的子目录（扫描根目录本身不列入结果），列出目录树中不含普通文件的目录。只包含其他空目录的上级目录也会列出，因此结果可能同时包含父目录和子目录。默认只列出结果，不修改文件系统。可将清单导出为 CSV：

```sh
spacehound empty-folders ~/Downloads
spacehound empty-folders ~/Downloads --output 空目录清单.csv
```

若要清理，请加 `--delete`。Spacehound 会逐项询问是否删除该目录，只删除你确认的项目。删除操作是非递归的：目录若仍含有子目录就无法删除；不会递归删除子目录、文件或其中的任何内容。

```sh
spacehound empty-folders ~/Downloads --delete
```

### 文件年龄分析

统计扫描文件的最后修改时间，并按距扫描时刻的年龄分组：最近 30 天、30–180 天、180–365 天和一年以上。分组及筛选使用扫描读取的最后修改时间，不使用创建时间。边界按 30、180 和 365 天划分。

使用 `file-age` 子命令可查看年龄分组统计，并按最小大小、目录和修改日期筛选文件，再按大小或修改时间排序。`--modified-after` 和 `--modified-before` 接受 `YYYY-MM-DD` 日期；这些条件可以组合使用。CSV 列为 `路径`、`大小_字节` 和 `最后修改时间`：

```sh
cargo run -- file-age ~/Downloads --directory Archive --min-size 104857600 --modified-after 2020-01-01 --modified-before 2023-01-01 --sort size --output 文件年龄清单.csv
```

在本地网页工作台中也可以查看各年龄组的文件数与占用。点击分组可展开明细；可同时设置目录、最小大小和日期筛选，并按大小或修改时间排序。启动网页的命令为：

```sh
cargo run -- web ~/Downloads
```

## 重复文件检查

`duplicates` 递归扫描指定目录中的普通文件，先按大小筛选，再用 BLAKE3 内容哈希确认字节内容完全相同的文件。不跟随目录内的符号链接；若扫描根路径本身是符号链接，则先解析并扫描其目标。结果按组列出文件路径、单个文件大小、重复文件占用、估算可释放空间和硬链接关系。

```sh
cargo run -- duplicates ~/Downloads
cargo run -- duplicates ~/Downloads --output 重复文件清单.csv
```

`duplicates --output` 将分组详情导出为带 UTF-8 BOM 的 CSV，列为 `重复组`、`单个文件大小_字节`、`文件数`、`文件占用合计_字节`、`可释放空间_字节`、`硬链接关系` 和 `文件路径`。同组文件各占一行，组按可释放空间从多到少排列；输出文件需位于扫描目录之外。完整空间报告也可包含重复组，并按输出扩展名保存为 JSON 或 CSV：

```sh
cargo run -- scan ~/Downloads --duplicates --output 空间报告.json
cargo run -- scan ~/Downloads --duplicates --output 空间报告.csv
cargo run -- candidates ~/Downloads --output 重复文件候选清单.txt
```

如需在不触碰个人目录的前提下验证真实 CLI 和 CSV 导出，可运行专用冒烟脚本：

```sh
bash scripts/smoke_duplicate_file_report.sh
```

脚本在 `$TMPDIR` 创建两份内容完全相同的文件，以及一份大小相同但有一个字节不同的文件；随后实跑 `spacehound duplicates --output`，检查终端汇总、CSV 表头、重复路径和可释放字节数，确认近似但不完全相同的文件不会被误报。脚本会自动清理临时目录。

`candidates` 输出供人工核对的带注释制表符文本，不是 CSV。每组按路径排序，首个路径标为 `保留`，其余标为 `候选`；该清单不执行删除。完整报告的扫描选项和 JSON/CSV 字段见“全量空间报告”一节。

重复文件占用按“单个文件逻辑大小 × 组内路径数”统计。可释放空间按保留一份内容副本估算，并扣除已识别为同一文件对象的硬链接路径。估算基于逻辑大小，不代表文件系统实际可回收的磁盘块；文件系统未提供文件身份或扫描不完整时，硬链接关系和估算也可能不完整。

启动本地网页工作台：

```sh
cargo run -- web ~/Downloads
```

重复文件视图支持路径和最小文件大小筛选，并可按可释放空间或重复文件占用排序。两个下载入口都会导出当前筛选结果，CSV 为 UTF-8 BOM 文件，Markdown 为表格；筛选与排序状态会带入导出请求：

```text
GET /duplicates.csv?path=target&min_size=1024&sort=occupied&order=desc
GET /duplicates.md?path=target&min_size=1024&sort=occupied&order=desc
```

重复文件视图只读扫描，不会删除或移动文件。请核对路径和用途，再自行决定是否清理。

在临时目录中一键实跑 CLI 和网页，验证重复检测、CSV 与 Markdown 报告及扫描前后文件状态：

```sh
bash scripts/smoke_duplicate_files.sh
```

脚本需要 Bash、Python 3、curl 和 Rust 工具链。它会在 `$TMPDIR` 创建两份相同内容的 12 字节文件和一份不同内容的文件，构建并实跑 CLI，再启动网页服务请求结果页、CSV 和 Markdown 报告。脚本检查重复组、路径、文件大小及可释放空间，确认不同内容的文件未被列入结果，并核对扫描前后样例文件内容和元数据一致；退出时自动清理临时目录。

验证 CLI、网页筛选与排序，以及浏览器下载的筛选 CSV（需要 `curl`、Python 3、Playwright 和 Chromium）：

```sh
bash scripts/smoke_duplicate_file_review.sh
```

脚本会创建多组重复文件和一份非重复文件，实跑 CLI 与网页服务，核对筛选、排序、CSV 下载内容及样例文件未被修改，并在结束时清理临时目录。

## 硬链接路径检查

`links` 根据文件系统身份查找指定文件在查找目录中的硬链接路径。Linux 和 macOS 可用 `ln` 创建样例；以下命令还创建一个内容相同但独立存储的副本，用于区分两种情况：

```sh
demo_dir=$(mktemp -d)
mkdir -p "$demo_dir/查找目录"
printf 'example content\n' > "$demo_dir/查找目录/原件.txt"
ln "$demo_dir/查找目录/原件.txt" "$demo_dir/查找目录/硬链接.txt"
cp "$demo_dir/查找目录/原件.txt" "$demo_dir/查找目录/独立副本.txt"
cargo run -- links "$demo_dir/查找目录/原件.txt" --root "$demo_dir/查找目录"
```

在 Windows 命令提示符中，可用 `mklink /H <链接路径> <现有文件路径>` 创建硬链接，再运行 `cargo run -- links "<现有文件完整路径>" --root "<查找目录完整路径>"`。创建硬链接要求两个路径位于同一卷；Unix 类系统也要求位于同一文件系统。

硬链接是同一个文件对象的多个路径名，写入任一链接都会修改同一文件。符号链接是另一种文件系统对象，本命令不会跟随或报告符号链接；内容相同的独立副本是不同文件对象，可由上面的 `duplicates` 命令按内容哈希发现，但不会被 `links` 归为硬链接。Linux 和其他 Unix 目标使用设备号与 inode 识别文件，Windows 使用卷序列号与文件索引；Windows 文件系统或运行环境若未提供这些元数据，相关路径无法识别，搜索可能不完整。其他平台若不提供这些身份信息，也无法报告硬链接组。

`scan` 结果会列出本次扫描范围内发现的硬链接组、共享路径及同一文件对象只计一次的实际分配空间；文件系统身份或分配空间不可用时会明确显示不可用。`links` 按目标文件列出查找目录中识别到的路径，并显示逻辑大小、同一对象的实际分配空间和系统硬链接总数（若平台提供）。扫描内找到的路径数与系统报告的链接总数分开显示；系统计数包括查找目录之外的链接，因此可能更大，未定位的链接可能位于扫描范围外，扫描不完整时也可能漏在范围内。删除硬链接组中的一个路径通常不会释放共享数据块；这些统计不预测可回收空间。目录无法读取或文件身份不可用时，结果会提示搜索可能不完整。相关命令只检查并报告，不会创建或删除文件。

## 查找仍被进程占用的已删除文件

Linux 上删除日志或临时文件后，若仍有进程打开该文件，文件系统会等最后一个文件描述符关闭后才回收其数据块。用文件系统中的任一现存路径作为 `--path`，即可检查该路径所在文件系统中当前可观察到的已删除普通文件：

```sh
cargo run --release -- open-deleted --path /var/log
```

命令只读取 Linux `/proc/<PID>/fd`，按设备号和 inode 合并同一文件对象；同一文件由多个描述符或进程共享时只计一次实际分配空间，同时列出可观察到的 PID、进程名、描述符、原路径、逻辑大小和实际分配空间。`--path` 必须存在，用于选择文件系统，而不是限制进程或路径搜索范围。可在 Linux 上运行真实进程冒烟验证：

```sh
bash scripts/smoke_open_deleted_files.sh
```

结果仅覆盖当前权限和进程命名空间可观察到的条目；受限条目会计数提示，未发现条目不表示磁盘空间已完全释放或文件系统状态正常。容器、`/proc` 的 `hidepid` 设置及普通用户权限都可能隐藏其他进程；在符合本机权限策略时，可用更高权限重跑以扩大观察范围。命令不会关闭文件、结束进程或修改文件。

发现占用后，先核对原路径、PID 与进程名称，确认对应应用或服务及其日志轮转、文件替换配置；再通过应用自身支持的重载、日志重开或正常停止流程，让进程主动关闭旧文件。随后重新运行命令，并用系统磁盘工具复核空间变化。不要仅凭本命令输出判断可立即回收的精确空间；稀疏文件、文件系统特性和其他进程仍可能影响最终结果。

## 本地网页工作台

启动网页工作台可浏览扫描结果、筛选大文件和文件年龄明细、展开目录、查看文件类型占比与目录分布，并导出清单：

```sh
cargo run -- web ~/Downloads
```

在网页的“目录占用”入口可查看目录层级和占用情况；展开目录可继续检查下级目录。默认报告按目录层级展示，可选择深度和同级排序；填写“最多排行”后，页面改为按累计占用展示所有层级中最大的前 N 个目录，扫描根目录包含在 N 行之内，大小相同时按路径升序排列。排行模式下深度和同级排序设置不生效；清空上限即可恢复层级视图。页面中的 CSV 或 Markdown 下载会保留当前排行上限或层级设置。扫描只读取文件，不会删除或移动内容。

大文件视图默认显示前 10 个匹配结果，可调整显示上限，并按大小依据或目录和路径排序；还可按最小大小、目录、类型和路径筛选。可导出当前显示项 CSV，或勾选项目后分别导出 CSV、Markdown 清理清单供人工核对。文件年龄视图可组合目录、大小和日期筛选，再下载当前结果 CSV。重复文件视图会显示扫描根目录、扫描规则、每组的全部路径、硬链接关系、文件大小和可释放空间，可按路径和最小文件大小筛选，按可释放空间或重复占用排序，并可下载 CSV 或 Markdown 清单。下载入口为 `/duplicates.csv` 和 `/duplicates.md`，文件名分别为 `spacehound-duplicates.csv` 与 `spacehound-duplicates.md`；导出会沿用当前页面的路径、最小大小、排序依据和排序方向筛选条件。大小及空间估算基于逻辑文件长度，不代表物理磁盘块的精确回收量。网页只帮助检查和导出，不会删除或移动文件。

要查看上面演示生成的具名快照，保持同一终端会话中的 `demo_dir` 变量，然后启动网页工作台：

```sh
spacehound web "$demo_dir/data"
```

默认仅监听本机 `127.0.0.1:7878`；在浏览器打开终端显示的地址。网页选择器可比较此扫描目录下的两份具名快照，也可将“当前”设为“本次扫描”；选择“之前”为 `before`、“当前”为 `current`，点击“比较快照”查看变化。需要时，在“文件路径筛选”和“变化方向”（全部变化、增长或缩减）中设置条件，再点击“筛选变化”；使用“下载变化清单 CSV”或“下载变化清单 JSON”导出结果。展开目录还可检查该目录中的文件变化。完成后在运行网页的终端按 `Ctrl+C` 停止服务，并可删除演示临时目录：

```sh
rm -rf "$demo_dir"
```

也可以在启动时用 `web --compare` 加载一份 Spacehound 二进制快照，网页会先显示它与本次实时扫描结果的比较；随后仍可用页面选择器比较此目录的具名快照。此选项不接受前面 `scan --output` 生成的 JSON 快照：

```sh
spacehound snapshot "$demo_dir/data" --output "$demo_dir/web-reference.snapshot"
spacehound web "$demo_dir/data" --compare "$demo_dir/web-reference.snapshot"
```

目录汇总按每个目录的完整树状空间变化展示，父目录汇总已包含子目录，不应将父子行重复相加。网页只在本机提供扫描结果，不会上传文件或执行删除。

## 故障恢复

先保留完整报错和原有快照，确认失败发生在构建、扫描、比较还是写出结果时，再按下列步骤处理。不要通过删除源文件、删除依赖锁定文件或覆盖唯一的旧快照来尝试恢复。

### CI 检查失败

先确认 CI run 对应当前要核验的提交，再查看失败步骤和完整日志；旧提交上的 run 不能证明当前提交通过或失败。在仓库根目录运行 `git rev-parse HEAD` 查看本地提交 SHA；已认证的 GitHub CLI 可列出最近 CI run 的 `headSha`、事件和结论，并查看指定 run 的日志：

```sh
git rev-parse HEAD
gh run list --workflow CI --limit 20 --json databaseId,headSha,event,status,conclusion,url
gh run view <run-id> --log
```

`push` run 的 `headSha` 应与待核验提交一致。`pull_request` run 检查的是 GitHub 提供的合并提交，不能将它的 `headSha` 直接当作 PR 分支头提交；本仓库的“验证检出提交”步骤会确认检出的 `HEAD` 等于事件提交 SHA，并确认 PR 头提交包含在该合并提交的历史中。PR 更新后，应查看更新后触发的 CI run。`cargo test --all --locked` 失败时，在同一提交重跑并复现失败后再修复；Clippy 通过或其他测试通过，不能单独证明该测试失败已解决。

### 本地扫描复验

需要核实当前源码的测试、release 构建和基本扫描行为时，在仓库根目录依次运行以下命令（需要 Rust、Cargo 和 Python 3）：

```sh
cargo test --all --locked
cargo build --release --locked
python3 scripts/smoke_scan_ci_recovery.py
```

该 Python 脚本自动找到本次 release 构建的二进制，在 `$TMPDIR`（未设置时使用系统临时目录）下创建临时夹具并核对实际扫描结果，不需要个人文件。扫描只读取样例文件，不会修改源文件。若某一步失败，保留完整输出，先处理该步骤的报错再继续。

### 安装或构建失败

- 提示找不到 `cargo` 或 `rustc`：确认已安装稳定版 Rust，重新打开终端后重试安装与运行步骤。
- 提示找不到 `Cargo.toml`：先切换到克隆得到的 `spacehound` 仓库根目录。
- 下载依赖失败：检查网络后重新运行 `cargo fetch --locked`；提示缺少编译器或链接工具时，安装系统的 C 编译工具链后重新构建。
- 只有 `spacehound` 命令找不到：检查 Cargo 可执行文件目录是否在 `PATH` 中，或在仓库根目录改用 `cargo run --locked -- scan "$HOME/Downloads"`。

### 路径无效或扫描不完整

`scan` 的根路径必须存在且是目录。检查路径拼写、外接磁盘是否挂载、当前目录是否正确，并给含空格的路径加上引号；不要把单个文件路径作为扫描根目录。

遇到权限不足或“未完整扫描”提示时，检查列出的目录是否允许当前用户读取和进入，并确认没有在扫描期间被移走或卸载。仅在符合本机权限策略的前提下调整访问权限，再用同一个根目录重新扫描。未完整扫描的结果不能作为完整占用或删除清单；比较时也不会把这些位置中未读到的文件直接当成已删除。

需要区分路径或权限问题与基本扫描行为时，可使用前面的“本地扫描复验”步骤。临时样例复验通过不能代替对原目录访问权限和扫描完整性的检查。

### 扫描或导出被中断

当前没有自动断点续扫功能。按 `Ctrl+C` 或终端退出后，修复导致中断的问题，再重新运行原命令即可；扫描不会删除或移动源文件。不要将中断时留下的快照或导出文件视为完整结果。保留之前成功保存的快照，使用新的输出文件名重跑，完成后再核对结果。

### 快照无法读取或比较失败

确认输入是成功保存的 JSON 快照或 Spacehound 快照，而不是 CSV、Markdown 报告或中断写出的文件。Spacehound 快照需由兼容的平台读取；仅修改文件扩展名不会转换格式。比较的两份数据必须对应同一个扫描根目录，第二个参数也可以直接使用该目录。

具名快照报“未找到”时，先用 `spacehound snapshots "$HOME/Downloads"` 核对快照是否保存在这个扫描目录下，以及名称拼写是否正确；使用 `compare --root` 时，两个位置参数都会按该目录下的具名快照名称解析。若报扫描根目录范围不同，请改用创建快照时的原目录比较，不能把另一个目录的快照当作当前扫描结果。扫描提示未完整读取时，先处理相应目录的访问或挂载问题，再重新保存快照；不完整扫描中缺少的路径不能据此判断为已删除。导出提示无法写入时，创建输出父目录，并将输出文件放在扫描根目录之外。

保留仍可读取的旧快照，修复路径或权限问题后，将当前目录重新扫描到另一个文件，再比较。以下示例沿用最小扫描流程的下载目录和报告目录：

```sh
mkdir -p "$HOME/spacehound-reports"
spacehound scan "$HOME/Downloads" --output "$HOME/spacehound-reports/current.snapshot"
spacehound compare "$HOME/spacehound-reports/baseline.snapshot" "$HOME/spacehound-reports/current.snapshot"
```

若旧快照已经损坏且没有备份，只能重新建立基线，不能从当前目录还原过去的扫描结果。网页启动参数 `web --compare` 只接受 Spacehound 二进制快照；JSON 快照请用命令行 `compare` 比较。

### 快照、CSV 或 Markdown 写入失败

检查输出文件的父目录是否存在、当前用户是否有写入权限，以及磁盘是否还有可用空间；输出目标应是普通文件路径，而不是目录或符号链接。先创建父目录，再选择新的文件名重试。输出文件必须位于扫描目录之外；父目录中如有符号链接，也要确认它指向的实际位置在扫描范围外。不要为了写出报告而改动被扫描文件。

### 已删除文件仍占用空间

`open-deleted --path` 仅支持 Linux，路径必须存在，且用于选择要检查的文件系统。结果受当前权限、容器可见范围和 `/proc` 访问限制影响；没有发现记录不代表空间已经释放。按本机权限策略扩大访问范围后可以重试，但不要直接结束不明进程。

发现记录时，先核对进程、原路径及对应服务，再通过应用支持的日志重开、重载或正常停止流程关闭旧文件。随后重新运行检查，并用系统磁盘工具复核；Spacehound 不会替你关闭文件或停止服务。

### 空目录删除失败

重新运行不带 `--delete` 的 `empty-folders`，核对失败路径及当前内容。目录可能已新增文件、仍包含子目录，或当前用户无权删除。仅在确认目录仍为空且权限允许后，再用 `--delete` 逐项确认重试；不要改用递归删除来绕过检查。未完整扫描的目录也应先解决访问问题，不能据此认定为空。

## 示例数据

`examples/duplicates` 包含不同目录中同名但内容不同的文件，以及文件名不同但内容相同的文件，可用于验证重复检测：

```sh
cargo run -- duplicates examples/duplicates
cargo run -- web examples/duplicates
```

需要验证重复文件命令对硬链接的可释放空间估算时，可运行 `examples/duplicates/创建硬链接样例.sh`。该脚本会在样例目录的隐藏运行时子目录中创建硬链接。

`examples/filetypes` 包含嵌套目录、无扩展名文件和大小写混合的扩展名，可用于查看文件类型分类：

```sh
cargo run -- scan examples/filetypes
cargo run --locked -- types examples/filetypes
cargo run --locked -- types examples/filetypes --files-export ./文件类型报告.csv
cargo run -- treemap examples/filetypes
cargo run -- web examples/filetypes
```

样例文件仅用于验证分类，不是可播放的媒体文件。

`examples/object_search` 包含两份路径中带有 `case` 的脱敏文本样例和一份未命中样例，可用于验证 `scan --path-contains` 的大小写不敏感路径筛选与 CSV 导出。

## 命令帮助

```sh
cargo run -- --help
cargo run --locked -- scan --help
cargo run -- snapshot --help
cargo run -- compare --help
cargo run -- types --help
cargo run -- large-files --help
cargo run -- duplicates --help
```
