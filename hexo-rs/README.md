# hexo-rs

本博客（Hexo 7.3.0 + Icarus 主题 + Insight 搜索 + 当前全部 Markdown 插件）的 **Rust 原生重写引擎**。

- **生成运行时不需要 Node 或 Hexo**：Markdown、代码高亮（highlight.js）以及 `_config.yml` 里配置的 5 个 `markdown-it-*` 插件在开发期打包成单个 JS bundle（`assets/renderer-bundle.js`），由 Rust 进程内嵌的 **QuickJS**（`rquickjs`）直接执行。
- **双模式**：
  - 默认 **improved（改进模式）**：保持 Icarus 页面结构与样式的同时修复原站缺陷（标签大小写冲突、缺失 canonical、RSS 链接失效、分页越界链接、OG 描述双重转义、Gitment 泄露 `client_secret`、正文相对链接/图片失效、构建时间漂移等）。
  - `--compat` **兼容模式**：复刻旧版 Hexo 行为（包括 `/page/0/` 分页链接、102 个独立大小写标签、`og:description` 双重转义、Gitment HTML 等）。

## 快速开始

在仓库根目录执行（或使用 `--root` 指定站点根目录）：

```bash
# 编译（如本机 cargo 配置了自定义 rustc-wrapper 且遇到 daemon 报错，可加：
#   env -u RUSTC_WRAPPER CARGO_BUILD_RUSTC_WRAPPER="" cargo build --release --manifest-path hexo-rs/Cargo.toml）
cargo build --release --manifest-path hexo-rs/Cargo.toml

# 默认改进模式 -> 输出到 _config.yml 的 public_dir（默认 ./public）
./hexo-rs/target/release/hexo-rs

# 兼容模式 -> 输出到指定目录（相对 -o 相对于当前工作目录解析）
./hexo-rs/target/release/hexo-rs --compat -o /tmp/blog-compat

# 清理：只删除 .hexo-rs-generated.json 清单中记录的文件，绝不批量清空目录
./hexo-rs/target/release/hexo-rs clean -o /tmp/blog-compat
```

CLI 参数与命令：
- `-r, --root <DIR>`：站点根目录（默认 `.`）。
- `-o, --output <DIR>`：输出目录（默认 `<root>/<public_dir>`）。
- `--compat`：切换为兼容模式。
- 子命令 `generate`（默认，可省略）与 `clean`。

## 兼容性验证结果（`--compat` vs 官方 Hexo）

官方 Hexo 基线为 **327 个逻辑路由**（229 个 HTML + 98 个非 HTML）。为排除文件系统大小写覆盖的干扰，我们还用 `scripts/dump_official_routes.cjs`（直接读取 Hexo `route` 内存流，不落盘）与 `examples/dump_virtual_routes.rs` 做了**逐路由精确比对**：

| 维度 | 结果 |
| --- | --- |
| 逻辑 HTML 路由集合 | **229 / 229 完全一致**（集成测试与 `tests/fixtures/expected_html_routes.json` 精确断言） |
| 非 HTML 逻辑路由集合 | **98 / 98 完全一致**（`tests/fixtures/expected_non_html_routes.json`） |
| **内存中 229 条逻辑 HTML 路由逐条 DOM 等价**（含 `tags/Git` 与 `tags/git` 各自独立比对） | **229 / 229 完全一致** |
| 上述 229 条逻辑路由去掉 `<!--!-->` 后的纯字节一致 | **209 / 229 直接字节相同**；剩余 20 个文件中，**19 个仅文章标签排序不同、1 个仅 `about` 构建时间不同**，把这两处归一化后其余字节 100% 相同（**0 处无法解释的代码差异**） |
| 非 HTML 资源 | **98 / 98 匹配**（CSS/JS/图片/manifest 直接字节相等；`content.json` 按 `link` 无序比较字段完全相同） |
| Markdown 正文与摘要逐字对比 | **63 / 63 正文、63 / 63 摘要逐字节相同** |

关于**物理落盘 HTML 数量**，两种引擎都遵循目标文件系统的大小写特性（行为一致）：

- **大小写不敏感文件系统**（默认 macOS APFS）：官方 Hexo 的 6 组大小写标签在内存里是 229 条路由，但写盘时互相覆盖成 223 个文件，且**哪一边的大小写最后写入胜出取决于异步顺序、每次干净构建可能不同**（实测两次官方干净构建中 `Cookie`/`kubernetes` 与 `cookie`/`Kubernetes` 的胜出方发生了反转）。`hexo-rs --compat` 用 BTreeMap 顺序写盘，稳定地让小写胜出，同样得到 223 个物理 HTML 文件。改进模式合并后得到 223 个规范页面。
- **大小写敏感文件系统**（Linux CI / 生产服务器）：`--compat` 输出 **229 个**独立 HTML 文件（与 229 逻辑路由一一对应）；改进模式输出 223 个规范页面 + **6 个带 canonical 的跳转页 = 229 个**物理 HTML 文件。

### 为什么还有 20 个文件的纯字节顺序差异？——官方 Hexo 自身的非确定性

1. **标签顺序**：Warehouse（`db.json`）按异步插入顺序持久化全局 Tag 表，实测多次干净加载顺序不同。Hexo 文章的 `post.tags`（影响文章底部标签链接顺序和 `article:tag` meta 顺序）跟随全局 Tag 表插入顺序而非 front-matter 书写顺序。Rust 引擎统一采用确定性顺序（文章标签链接与 `og:tag` 采用 front-matter 原始顺序，`content.json` 文章按日期降序）。
2. **构建时间漂移**：像 `about` 这类未写 `date` 的源页面，Hexo 会填入当前时刻，导致每次构建 `datePublished`、OG `article:published_time` 与许可块“发布于”都变。Rust 不伪造发布时间（`date=None`）。
3. **Inferno 空 Fragment 注释**：`<!---->`/`<!--!-->` 占位注释不影响 DOM，兼容模式保留以贴近官方输出。

## 改进模式修复了哪些原站不足

以下问题均在官方输出与改进模式输出上做过自动检查对比：

1. **大小写冲突标签合并**：`Electron`/`electron`、`Git`/`git`、`Kubernetes`/`kubernetes`、`Cookie`/`cookie`、`Gogs`/`gogs`、`Drone`/`drone` 这 6 组在旧版大小写不敏感服务器上互相覆盖、在大小写敏感服务器上又分裂权重。改进模式合并为 **96 个标签页**，文章并集去重；**非冲突标签 slug 原样保留**（不会把非冲突标签强制改成小写）。文章标签链接、`article:tag` meta、`content.json`、侧栏标签云都指向合并后的规范 URL。在大小写敏感文件系统上，非规范大小写路径额外生成带 `<link rel="canonical">` 的 meta-refresh + JS 跳转页；在大小写不敏感文件系统上自动跳过跳转页以免覆盖合并页（通过输出目录创建探针文件自动检测）。
2. **完整的 canonical**：旧版只有文章/`about` 有 canonical，首页分页、归档、列表页都没有。改进模式为所有页面输出自指或干净分页 URL 的 canonical（如 `/page/2/`、`/tags/`、`/categories/`、`/tags/git/`）。归档/标签/分类页的 `robots: noindex` 策略保持原样。
3. **RSS/Atom 订阅真正可用**：原站侧栏 RSS 图标指向 `/`，`<head>` 里甚至没有可用的 feed 链接。改进模式生成标准 Atom 1.0 `/atom.xml`（最新 30 篇），所有页面 `<head>` 加入 `alternate` feed 链接，侧栏 RSS 图标改为 `/atom.xml`；同时生成 `sitemap.xml`（收录可索引页面的 canonical URL，排除带 `noindex` 的归档/标签页）。
4. **OG 描述双重转义**：旧版 `og:description` 把 `escapeHTML` 的结果交给 Inferno 再转义一次，出现 `&amp;#x2F;`。改进模式只转义一次。
5. **Gitment OAuth secret 泄露**：旧版 Gitment 评论配置中的 `client_secret`（`0216a1a4...2250`）被明文输出到全站每一个 HTML 文件里，且 Gitment 服务早已不可用。改进模式不再输出该 secret 与失效的 Gitment 初始化脚本，改为指向仓库 Issues 的安全评论入口。
   > **安全提醒**：请尽快到 GitHub Settings → Developer settings → OAuth Apps 撤销/重置该 OAuth App 的 secret（它已随历史静态网页公开过），之后可顺手从 `_config.icarus.yml` 删除该字段。
6. **修复全部 22 处失效内部链接/图片引用**（官方输出有 18 个页面含 22 处失效引用，改进模式降至 **0**）：
   - 分页器在首页仍输出 `<a href="/page/0/">上一页</a>`、末页仍输出指向不存在下一页的 `<a>`（`/page/8/`、`/archives/page/5/` 等）：改进模式在禁用态用 `<span>` 替代 `<a>`，保留原有外层 `is-invisible` class，视觉布局不变。`/page/1/` 之类的链接也不再产生。
   - 正文中未写协议头的裸域名链接（如 `[blog.erguotou.me](blog.erguotou.me)`、`[www.ahetyy.com](www.ahetyy.com)`）被浏览器当作相对路径解析：自动补 `https://`（并排除 `.md`/`.png`/`.html` 等文件扩展名避免误判）。
   - 正文相对文章链接（如 `[...](./my-jev-full-journey)`）：在文章页和标签页摘要里都会因相对路径或缺 `.html` 而 404，改进模式解析到对应文章后改写为根路径 `/my-jev-full-journey.html`。
   - 正文错位图片路径（如 `attachment-in-ghost` 中的 `storage/blog_images/qiniu-upload.png`，实际文件在 `source/images/ghost/`）：通过 `source/` 图片索引按唯一文件名找回并改写为根相对 URL；同时把相对图片路径统一规范为根相对路径，避免列表页/标签页中相对图片失效。
7. **确定性构建**：文章按 `-date`（再按路径）排序，标签按名称排序；所有输入和输出顺序固定，两次干净构建产物字节级完全一致（没有随机插入顺序和当前时间戳漂移）。
8. **跨平台时区确定性**（复核中补充修复）：原版 `_config.yml` 的 `timezone:` 为空时，Hexo 直接跟随运行机器的本地时区，导致在 UTC+8 电脑上生成的时间与在 UTC 时区的 CI 服务器上生成的 ISO 时间/归档月份可能相差 8 小时。`hexo-rs` 统一使用站点时区解析无时区 front-matter 日期并格式化输出：优先读取 `_config.yml` 的 `timezone:`，未设置时固定使用 `Asia/Shanghai`（与作者撰写时间一致），不再受 CI 机器 `TZ` 或 `/etc/localtime` 影响（已在 `TZ=UTC`、`TZ=America/New_York`、`TZ` 未设置三种环境下验证生成产物字节级完全一致）。
9. **支持 front-matter `slug` 覆盖**（复核中补充）：与 Hexo 一致，front-matter 非空 `slug` 优先于文件名作为文章 slug；`google_analytics: false` 或留空 `tracking_id` 也会立即关闭 GA 脚本注入。

### 性能（release 构建，冷输出目录、无 `db.json` 缓存）

在本机实测：

- 官方 Hexo 7.3.0：总 wall time 约 **1.77 s**（Hexo 自报 `Files loaded in 407 ms` + `327 files generated in 892 ms`），CPU user 时间约 2.6 s。
- `hexo-rs` release：进程内总耗时约 **0.84–0.92 s**（模型+QuickJS 渲染 63 篇 Markdown 约 0.78–0.80 s，模板渲染 223 页约 0.03–0.08 s，原子写盘约 0.04 s），wall time 约 **0.85–0.93 s**，CPU user 时间约 0.85 s。整体墙钟时间约为官方的一半，且单线程占用更低。

## 目录结构与工作原理

```text
hexo-rs/
├── Cargo.toml
├── assets/
│   ├── renderer-bundle.js    # 开发期打包的 markdown-it + 插件 + highlight.js + Hexo 渲染规则
│   ├── component-js/         # Icarus Insight 等组件 JS（与官方产物字节一致）
│   └── theme/                # Icarus 编译后的 CSS 与静态图片/SVG/主题 JS（include_bytes! 内嵌）
├── scripts/
│   ├── build-renderer-bundle.mjs # 开发期用 Node 把 node_modules 里的渲染栈打包成 QuickJS bundle
│   ├── export_hexo_locals.cjs    # 导出 Hexo 官方 Markdown 渲染快照供逐字比对
│   └── compare_site.py           # 纯 Python 标准库 DOM/资源对比脚本
├── src/
│   ├── frontmatter.rs        # hexo-front-matter 等价实现（含无起始 --- 的 legacy YAML、tab 转空格、本地时区转 UTC）
│   ├── markdown.rs           # 内嵌 QuickJS 运行时，调用 renderer-bundle.js 的 __hexoRender
│   ├── filters.rs            # Hexo external_link、摘要切分（<!--more-->）、代码块占位还原等过滤逻辑
│   ├── model.rs              # 配置浅合并（_config.yml + 主题配置）、Post/Tag/Category/Page 模型、标签合并视图
│   ├── template.rs           # 用 Rust 直接实现 Icarus 的 Inferno JSX 模板（含 template_locals、_config.post.yml 合并、zh-cn 时间/阅读时长格式化）
│   ├── improve.rs            # 改进模式专属的 LinkFixer（链接与图片修复）
│   ├── generator.rs          # 分页、归档、标签路由、tags/categories 聚合页、Insight content.json、feed/sitemap、原子写入与清单清理
│   ├── util.rs               # encodeURI/url_for、Inferno/Hexo 转义、CDN、moment token 格式化等
│   ├── main.rs               # clap CLI
│   └── lib.rs
└── tests/
    ├── fixtures/             # 官方 229 HTML + 98 非 HTML 逻辑路由基准清单
    └── site_generation.rs    # 集成测试
```

### 关于 `_config.post.yml` 与多配置合并

Hexo 的 `hexo-renderer-inferno` 在 `template_locals` 里做浅合并：`base = Object.assign({}, site_config, theme_config)`，当 `page.layout` 为 `post` 或 `page` 时依次叠加站点根目录 `<base>/_config.{layout}.yml` 与主题目录 `<theme>/_config.{layout}.yml`，再叠加 front-matter 非保留字段（`stripConfig`）。这就是文章页侧栏显示 profile（头像回退 `/img/avatar.png`、圆角）+ tags 而普通页显示 profile（`/images/avatar.jpg`）+ recent_posts + tags 的原因，Rust 版完整复刻了这一逻辑。

## 开发与测试

以下步骤仅在**开发期**需要 Node；生成博客本身只需要编译出的 `hexo-rs` 二进制。

```bash
# 1. Rust 单元测试 + 集成测试（10 个测试，含 327 路由精确断言、标签合并、Linux 大小写跳转页模拟、跨时区确定性、manifest 安全清理）
env -u RUSTC_WRAPPER CARGO_BUILD_RUSTC_WRAPPER="" cargo test --manifest-path hexo-rs/Cargo.toml

# 2. Markdown 63/63 逐字一致性复验（需仓库根目录已 yarn install）
node hexo-rs/scripts/export_hexo_locals.cjs /tmp/hexo-locals.json
env -u RUSTC_WRAPPER CARGO_BUILD_RUSTC_WRAPPER="" cargo run --quiet --example check_markdown \
  --manifest-path hexo-rs/Cargo.toml -- /tmp/hexo-locals.json
# 预期输出：full match: 63/63, excerpt match: 63/63

# 3. 若修改了 Markdown 管线或升级了 markdown-it / highlight.js，重新打包 QuickJS bundle：
yarn install
node hexo-rs/scripts/build-renderer-bundle.mjs

# 4. 全站 compat DOM 对比（先准备一份官方输出目录 official_dir，再用 --compat 生成 compat_dir）：
./hexo-rs/target/release/hexo-rs --compat -o /tmp/blog-compat
python3 hexo-rs/scripts/compare_site.py <official_dir> /tmp/blog-compat --compat
```

# 5. 内存逻辑路由逐条对比（不受文件系统大小写覆盖影响）：
node hexo-rs/scripts/dump_official_routes.cjs /tmp/official-routes.json
env -u RUSTC_WRAPPER CARGO_BUILD_RUSTC_WRAPPER="" cargo run --quiet --example dump_virtual_routes -- /tmp/rust-routes.json --compat
python3 hexo-rs/scripts/compare_site.py /tmp/official-routes.json /tmp/rust-routes.json --compat
```

## CI/CD 与分支结构

- **`master` 分支**：Rust 引擎（`hexo-rs`）及当前博客源码；原版 Node/Hexo 源码保留在 **`legacy-hexo` 分支**（指向原 `master` 提交 `9b00898`）。
- **GitHub Actions**：`.github/workflows/build.yml` 在 push 到 `master`（或手动触发、PR）时于 `ubuntu-latest` 上：
  1. 安装 stable Rust 并缓存 Cargo 构建产物，执行 `cargo test --release`；
  2. 调用公共脚本 `hexo-rs/scripts/build-blog.sh` 编译 release 二进制并用改进模式生成 `public/`（**全程不需要 Node**）；
  3. 检查无 Gitment secret 泄露、冒烟验证 `--compat` 模式可正常生成；
  4. 打包并上传两份构建产物（`public.tar.gz` 网站包、`hexo-rs-x86_64-unknown-linux-gnu.tar.gz` 编译后的 Linux 二进制）到 GitHub Actions Artifacts；
  5. push 到 `master` 时通过 `peaceiris/actions-gh-pages` 将 `public/` 发布到 `gh-pages` 分支（仓库 GitHub Pages 已配置为从 `gh-pages` 根目录发布，分支为强制更新分支但本工作流不监听它，不会触发循环构建）。工作流使用内置 `GITHUB_TOKEN`，无需额外配置 secret。
- **Vercel（当前 `blog.erguotou.me` 托管平台）**：经核实线上域名由 Vercel 构建发布（README 旧的 Netlify/Travis 徽章已同步替换为当前 GitHub Actions 徽章）。仓库根 `vercel.json` 指定 `"buildCommand": "bash hexo-rs/scripts/build-blog.sh public"`、`"outputDirectory": "public"`、`"framework": null`，使 Vercel 也使用同一个 Rust 脚本构建，而不是回退到默认 Hexo 构建。Vercel 构建环境同为大小写敏感的 Linux，因此线上改进版会包含 223 个规范页面 + 6 个别名跳转页（共 229 个 HTML）。
- **本地使用 CI 同款脚本**：`bash hexo-rs/scripts/build-blog.sh [输出目录]`（不传参数时输出到 `public/`；脚本会在最后移除内部状态清单 `.hexo-rs-generated.json` 以保证发布目录干净；如需本地增量清理旧文件，可直接运行 `./hexo-rs/target/release/hexo-rs`）。

## 已知边界

- 本引擎针对**当前博客的技术栈**（Hexo 配置、Icarus 主题、Insight 搜索、`_config.post.yml`/`_config.icarus.yml` 多配置机制、已配置的 Markdown 插件）实现。它不是通用的 Hexo 插件运行时：任意第三方 JS Hexo 插件（如额外注册新路由/新标签的 JS 插件）和更换其他主题不在支持范围内；但 `_config.yml` 中 `markdown.plugins` 里的 `markdown-it-*` 插件会在打包 bundle 时自动读取。另外，当前 63 篇文章均未使用 Hexo 自定义 Nunjucks 标签（`{% ... %}`，已扫描确认为 0 处）；若未来新文章引入 `{% post_link %}` / `{% asset_img %}` 等 Hexo 标签插件，需要先扩展渲染管线才能保持与 Hexo 一致。
- 主题 Stylus 样式与浏览器端 JS 使用官方 Icarus 预编译产物内嵌（已验证字节一致），因此修改 Stylus 后需要重新导出 `assets/theme/css/`。
