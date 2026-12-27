# Inlay 的本地检查与发布验证

## 开发时

在仓库根目录使用 Node 22 和仓库指定的 Rust 工具链。

```sh
node .github/ci/feedback.mjs --watch
node .github/ci/feedback.mjs --watch --outline
node .github/ci/feedback.mjs inlay-editor tools::latex::
```

第一条在保存时增量检查 inlay-app 和测试代码。第二条追加大纲状态机回归。第三条单次检查指定包并运行筛选出的测试。连续保存会合并等待中的请求，正在运行的 Cargo 命令结束后只执行最新的一次检查。保留常用构建目录有利于增量编译。

提交前可单独运行以下检查。

```sh
node .github/ci/scope.mjs
node --test .github/ci/*.test.mjs release/common/*.test.mjs release/infra/*.test.mjs
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy -p xtask --locked --no-default-features --bin xtask-server -- -D warnings
cargo xtask test --all
```

最后一条在 Unix 运行，包含仓库结构检查。Windows 使用 `cargo test --workspace --locked`。macOS CI 直接运行带 `--no-fail-fast` 的全量 Cargo 测试。Ubuntu 继续负责分层、文件大小、Clippy 配置和生成资源检查。

## CI 分流

- main 推送和手动运行始终跑全量。PR 用共同祖先到分支头的完整差异。移动文件按删除与新增分别判断，缺少历史、强推、空差异和未知路径都走全量。
- PR 默认仅记录分类。查看 Inspect pull request 摘要，累计审计至少 20 个真实 PR，确认没有误判，且分支保护使用 `CI result` 汇总检查后，才将仓库变量 `INLAY_DOCS_PR_AUDITED` 设为实际审计数量。删除变量恢复全量。历史推送回放不计入 PR 样本。
- 仅根目录两份 README 和两份双语发布说明属于白名单。校验版本、日期、顺序和重复项，以及 README 的本地路径、页内锚点和外链格式。外部服务临时不可用不影响检查。

## 准备日期版本

产品版本只用 `YY.MMDD.R`。按北京时间计算，月日始终四位，序号从 1 开始且不补零。例如 `26.1231.9` 之后是 `26.1231.10`，次日首版是 `27.0101.1`。

开发期间保持 `VERSION` 不变。在 `release/notes/zh-cn.md` 和 `release/notes/en.md` 顶部各写一节 `## Unreleased`，每份至少有一条以 `- ` 开头的说明。准备发布时同步远端标签，在 main 上运行以下命令，再把版本文件和两份说明一起提交。

```sh
git fetch origin --tags
node release/common/prepare-version.mjs
node .github/ci/scope.mjs
```

准备命令只读远端日期标签，核对上版提交和本地历史后更新三个文件。当天重跑不会占号。跨日重跑会改写尚未发布的首节。构建只读取 `VERSION`。推送标签时，Release 根据本次工作流创建时间和上个正式标签复核日期和序号。跨日重试同一次工作流仍按首次触发的日期验证。

## 打包和发布

1. 等候目标提交在 main 上由 push 触发的 CI 成功。最新尝试必须同时包含格式与静态检查、Ubuntu、macOS、Windows 四项成功记录。如果需要重跑，请选择全部任务。两份发布说明首条都要匹配 VERSION。
2. 在可信的 main 上手动运行 Release。下列命令明确关闭两个发布渠道。演练仍会在打包步骤使用签名密钥，检查四份更新清单、五个安装包、Debian 签名和六个服务摘要。演练还会为对应目标写入默认分支的依赖缓存。

```sh
gh workflow run release.yml --ref main -f servers=shadow -f publish_r2=false -f publish_github=false
gh workflow run release.yml --ref main -f servers=reuse -f publish_r2=false -f publish_github=false
```

3. `shadow` 对比同一提交的预构建和现场构建，使用现场产物。核对差异后再测试 `reuse`。预构建由 Remote Servers 在 main 上独立完成，保留 7 天。复用前核对仓库、工作流、提交、运行与尝试、制品 ID、归档摘要、文件集合、大小和 SHA-256。未命中将从源码构建，已验收产物在传递中再次变化则终止发布。
4. 正式发布须另获授权。推送 `v<VERSION>` 标签会发布到 R2 和 GitHub。手动打开任一渠道同样要求版本标签。发布前复查 CI，R2 先上传版本文件，再更新索引，随后验证公开下载和 Range 请求。GitHub 仅展示五个桌面安装包。
5. 标签默认尝试复用。需要回退时将仓库变量 `INLAY_SERVER_MODE` 设为 `rebuild`，暂停后续预构建且标签从源码打包。设为 `shadow` 可继续比较。手动运行以表单中的模式为准。回退不应移除 CI 校验和验签。

## 性能实验

在可信 main 上手动运行 CI experiments。默认的 tests 用相同提交比较 Cargo 和 Nextest 双分片。另跑文档测试，核对分片互斥性、用例和忽略项，汇总最慢的 20 项与 Cargo 各构建单元计时。只有 Cargo 报告区分了阶段才列出阶段用时。可选的大型 Mac 需要组织支持和单独的费用授权。

release-profiles 在 Mac 和 Windows 上轮换 fat LTO 单单元、Thin LTO 单单元、Thin LTO 四单元，分别冷构建三次。运行启动、滚动、文件内查找和终端吞吐基准，记录主程序体积。构建时间降幅至少 10%、各性能指标退化不超过 3%、二进制体积增长不超过 5% 才值得继续做正式安装包对比。实验不会修改生产配置。

每组至少三轮同提交对照，累计十轮后看中位和 P90。统计从触发到最慢任务完成的时间和总机器分钟，包括预构建、排队与归档传输，单列失败、取消和重跑。只有整条 CI 中位耗时至少下降 15%、P90 未增加、机器分钟增幅不超过 20%，且覆盖与失败传播等价，才考虑把分片设为默认。保留独立 Performance trends 的 300 秒观测窗口。
