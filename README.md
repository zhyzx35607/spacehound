# Spacehound

Spacehound 是一款本地磁盘空间分析工具。它递归扫描指定目录，展示目录占用、文件类型、大文件和重复内容。保存同一路径的两次扫描后，还可以比较期间的变化，快速找出增长最多的目录、新增的大文件和已经缩小的目录。

扫描和比较只分析、展示文件信息，不会自动删除文件。重复文件检查通过文件大小预筛选，再以内容哈希确认文件是否相同。

## 安装

需要安装 Rust 工具链（包含 `cargo`）。已有 Cargo 时，可以直接安装：

```sh
cargo install --git https://github.com/zhyzx35607/spacehound spacehound
```

也可以克隆仓库后从本地安装：

```sh
git clone https://github.com/zhyzx35607/spacehound.git
cd spacehound
cargo install --path .
```

安装完成后可直接运行 `spacehound`。在仓库目录中，也可以用 `cargo run --release --` 运行相同命令。

## 快速开始

扫描目录并查看空间概况：

```sh
spacehound scan ~/Downloads
```

查找重复文件：

```sh
spacehound dupes ~/Downloads
```

保存目录快照，并在之后再次扫描同一路径：

```sh
spacehound snapshot ~/Downloads --output downloads-before.snapshot
# 一段时间后再运行，保存第二次扫描
spacehound snapshot ~/Downloads --output downloads-after.snapshot
spacehound compare downloads-before.snapshot downloads-after.snapshot
```

比较结果按目录增长量和缩减量排序，并列出新增文件。目录结果包含完整路径、变化量和当前大小；新增文件按大小排序，帮助快速定位空间变化。省略 `--output` 时，快照保存在扫描目录的父目录，文件名为 `.<目录名>.spacehound-<时间戳>.snapshot`。快照不能保存在扫描目录内部，以免后续扫描把快照文件本身计入结果。需要保留多次扫描时，建议用 `--output` 指定不同的快照文件名。

启动本地网页工作台：

```sh
spacehound web ~/Downloads
```

打开增长和缩减视图：

```sh
spacehound web ~/Downloads --compare downloads-before.snapshot
```

网页会将指定快照与当前目录的扫描结果比较。点击增长或缩减结果中仍存在的目录，可以跳到当前扫描目录树中的对应位置；已删除的目录会显示不存在提示，新增文件也可以跳到其所在目录。

## 命令说明

- `spacehound scan <目录>`：统计目录占用、文件类型分布和大文件排行。
- `spacehound dupes <目录>`：查找内容相同的文件，并显示文件路径和可释放空间。
- `spacehound snapshot <目录> [--output <快照>]`：扫描目录并保存快照；后续比较时应使用同一路径的快照。
- `spacehound compare <旧快照> <新快照>`：比较两次扫描，列出增长目录、缩减目录和新增文件。
- `spacehound candidates <目录> [--output <文件>]`：生成重复文件候选清单，不会执行清理。
- `spacehound web <目录> [--compare <快照>] [--bind <地址>]`：打开本地网页检查界面；提供 `--compare` 时同时展示增长与缩减结果。默认只监听本机地址 `127.0.0.1:7878`。

查看完整参数和帮助：

```sh
spacehound --help
spacehound snapshot --help
spacehound compare --help
```

## 网页检查

网页工作台可以展开目录树，查看大文件、重复文件和可选的增长比较结果。比较视图展示目录变化及新增文件的完整路径，并可从变化项跳到当前扫描目录树中的位置。网页比较只读取快照并扫描当前目录，不会自动删除文件。

重复文件检查页面也支持人工选择重复文件，并在确认后将所选文件移入系统废纸篓或指定的隔离目录。请先核对完整路径，再决定是否执行该操作。

## 使用示例

假设 `~/Downloads` 中原有文件 `archive.zip`，之后该文件变大，并新增了 `video.mp4`。分别保存前后快照，再比较：

```sh
spacehound snapshot ~/Downloads --output before.snapshot
# 文件变化后
spacehound snapshot ~/Downloads --output after.snapshot
spacehound compare before.snapshot after.snapshot
```

结果会显示 `archive.zip` 所在目录的增长量和当前大小，并按文件大小列出新增的 `video.mp4`。若期间有文件被删除，包含这些文件的目录会显示缩减量。

## 本地运行说明

Spacehound 在本机读取指定目录，不需要云端账户，也不会上传扫描结果。扫描耗时取决于文件数量、磁盘速度和需要计算哈希的候选文件大小。符号链接目录不会作为普通目录递归跟随。快照包含扫描根路径及文件路径和大小；请妥善保管快照文件，并使用同一路径的快照进行比较。
