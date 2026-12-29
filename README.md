![build-info](https://travis-ci.org/erguotou520/HexoBlog.svg)
[![Netlify Status](https://api.netlify.com/api/v1/badges/51b3b9d2-581b-429f-bd2e-4b9f3da7c4c0/deploy-status)](https://app.netlify.com/sites/elastic-shockley-940ec0/deploys)

Hexo blog

[点击访问博客](https://blog.erguotou.me)

## 使用 Rust 引擎生成（hexo-rs）

本仓库内置了用 Rust 重写的静态站点生成引擎 [`hexo-rs`](./hexo-rs/README.md)，**生成时无需 Node/Hexo**，默认改进模式会修复原站的标签大小写冲突、缺失 canonical、RSS 链接失效、分页越界链接、OG 描述双重转义、Gitment secret 泄露与正文失效链接等问题，并提供 `--compat` 兼容模式复刻旧版 Hexo 输出（223/223 页面 DOM 一致，63/63 正文逐字一致）。

```bash
cargo build --release --manifest-path hexo-rs/Cargo.toml

# 默认改进模式，输出到 public/
./hexo-rs/target/release/hexo-rs

# 旧版兼容模式
./hexo-rs/target/release/hexo-rs --compat -o /tmp/blog-compat
```

详细说明与验证方式见 [hexo-rs/README.md](./hexo-rs/README.md)。

### 分支与自动部署

- `master`：Rust 版博客引擎与站点源码；`legacy-hexo`：原 Node/Hexo 版备份分支。
- `.github/workflows/build.yml`：push 到 `master` 时运行 Rust 测试，用 `hexo-rs` 打包网站与 Linux 二进制（GitHub Actions Artifacts），并将生成的 `public/` 部署到 `gh-pages` 分支。
- `netlify.toml`：Netlify 也使用同一个 Rust 构建脚本（`hexo-rs/scripts/build-blog.sh`）生成并发布 `public/`。
