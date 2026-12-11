# Spacehound：本地磁盘空间检查工具

Spacehound 是一款在本机运行的磁盘空间检查工具。扫描照片、下载或备份目录后，它会按文件大小筛选候选项，再读取内容进行比对，找出文件名不同但内容完全相同的文件，并按重复占用从多到少列出重复组。

扫描和重复检测只读取文件。Spacehound 不会自动删除或移动文件；清单供你逐项检查，再由你使用文件管理器人工清理。

## 功能

- 递归统计目录大小、文件类型和大文件。
- 先按大小筛选，再用 BLAKE3 内容哈希确认重复文件。
- 展示重复组中的每个文件路径、组内重复占用和保留一个实际副本后的可释放空间。硬链接（包括扫描目录外的链接）不会被重复算作可释放空间。
- 在本地网页中浏览和筛选重复组、复制文件路径，并将清单导出为 CSV。
- 不提供自动清理操作，避免误删重要文件。

## 安装与运行

需要 Rust 工具链（包含 Cargo）。克隆仓库后，可直接运行：

```sh
git clone https://github.com/zhyzx35607/spacehound.git
cd spacehound
cargo run -- scan ~/Downloads
```

也可以安装为命令：

```sh
cargo install --path .
spacehound scan ~/Downloads
```

查找重复文件：

```sh
cargo run -- duplicates ~/Downloads
```

启动本地网页工作台：

```sh
cargo run -- web ~/Downloads
```

终端会显示网页地址。默认仅监听本机 `127.0.0.1:7878`。扫描结果不会上传到网络。

## 人工检查与清理

先用 `duplicates` 命令查看重复组，或启动 `web` 在浏览器中展开分组。每组会列出所有路径和可释放空间；网页可复制单条路径，也可下载 CSV 清单。按路径确认文件内容和用途后，再通过系统文件管理器人工删除你确认多余的副本。Spacehound 本身不会执行删除或移动。

可释放空间按每组保留一个实际文件副本估算。同一内容的硬链接共享磁盘数据，不会被当作额外可释放空间；其他副本的实际占用会计入估算。扫描后若其他程序更改了文件，清单可能过时，清理前请再次核对。

## 示例数据

仓库中的 `examples/duplicates` 包含两类容易混淆的情况：不同目录中同名但内容不同的文件不会被归为重复；文件名不同但内容相同的文件会被归为一组。可运行：

```sh
cargo run -- duplicates examples/duplicates
cargo run -- web examples/duplicates
```

需要验证硬链接的空间估算时，可先运行 `examples/duplicates/创建硬链接样例.sh`。它会在样例目录的隐藏运行时子目录中创建一个与发票样例指向同一数据的硬链接；硬链接不应增加可释放空间估算。

查看命令帮助：

```sh
cargo run -- --help
cargo run -- duplicates --help
```
