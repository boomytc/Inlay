# Inlay 协作约定

## 版本与发布

- 产品只用北京时间的日期版本 `YY.MMDD.R`。日常提交、测试和构建不改 `VERSION`，待发内容写入双语更新日志顶部的 `## Unreleased`。
- 正式发布前按 [.github/ci/README.md](.github/ci/README.md) 运行 `node release/common/prepare-version.mjs`，把 `VERSION` 和两份更新日志一起提交。推送版本标签会直接公开发布。
