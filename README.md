# Spacehound

Spacehound 是一款本地运行的磁盘空间侦察工具。它递归扫描指定目录，汇总目录占用、文件类型和大文件，并通过文件大小预筛选、内容哈希复核来查找重复文件。你可以在终端快速查看结果，也可以打开本地网页检查文件，并在人工确认后将选中的文件移入系统废纸篓或隔离目录。

Spacehound 默认只读扫描，不会自动删除或移动文件。重复文件检测依据内容是否完全相同，而不是文件名是否相同。

## 安装

需要安装 Rust 工具链（包含 `cargo`）。已有 Cargo 时，可用一条命令安装最新版：

```sh
cargo install --git https://github.com/zhyzx35607/spacehound spacehound
```

也可以克隆仓库后在本地安装：

```sh
git clone https://github.com/zhyzx35607/spacehound.git
cd spacehound
cargo install --path .
```

安装完成后，`spacehound` 命令可从终端直接运行。也可以跳过全局安装，在仓库目录中用 `cargo run --release --` 执行相同命令。

## 快速开始

扫描目录并查看空间概况：

```sh
spacehound scan ~/Downloads
```

查找重复内容并查看每组可释放空间：

```sh
spacehound dupes ~/Downloads
```

生成删除候选清单，供你在其他工具或流程中审核；生成清单不会执行清理：

```sh
spacehound candidates ~/Downloads --output candidates.txt
```

启动本地网页工作台：

```sh
spacehound web ~/Downloads
```

启动后，终端会显示本地访问地址。用浏览器打开该地址即可检查扫描结果。默认只监听本机地址；需要指定监听地址时可使用 `--bind`，例如 `spacehound web ~/Downloads --bind 127.0.0.1:8787`。

## 命令说明

- `spacehound scan <目录>`：递归统计目录空间占用、文件类型分布和大文件排行。
- `spacehound dupes <目录>`：按大小筛选候选文件，再计算内容哈希确认重复组；每组展示文件路径、文件大小和移走多余副本后可释放的空间。
- `spacehound candidates <目录> [--output <文件>]`：输出重复文件候选清单，不会更改文件。
- `spacehound web <目录> [--bind <地址>]`：打开本地检查界面，可展开目录树、筛选大文件和重复组，并检查候选文件。

CLI 参数和帮助：

```sh
spacehound --help
spacehound scan --help
```

## 网页检查与安全处理

网页工作台将扫描结果分为目录、大文件和重复文件视图。你可以展开目录、按大小筛选大文件或重复组，并查看重复组中的路径与可释放空间。只有在勾选候选文件并点击确认操作后，Spacehound 才会将选中的文件移入系统废纸篓或你指定的隔离目录；源文件不会被静默删除。隔离目录用于保留待进一步审核的文件。

建议先查看候选路径，再逐组确认。扫描期间文件若被其他程序修改，显示的大小或哈希结果可能随之变化；请在处理前确认路径和文件内容。不要把网页服务暴露到不可信网络。

## 使用示例

假设 `~/Downloads` 中包含两个内容相同的文件，运行：

```sh
spacehound dupes ~/Downloads
```

输出会列出重复组的文件路径、组大小和可释放空间。若有两个相同的 20 MiB 文件，该组最多可释放 20 MiB；空间估算按每组保留一个副本计算。实际处理哪些文件由你在网页中选择并确认。

## 本地运行说明

Spacehound 在本机读取你指定目录，不需要云端账户或上传扫描结果。扫描耗时取决于文件数量、磁盘速度以及需要计算哈希的候选文件大小。符号链接目录不会作为普通目录递归跟随，避免扫描意外越出指定目录。请按当前操作系统和文件系统提供的废纸篓能力使用对应的移入废纸篓功能；若不可用，可改用隔离目录。
