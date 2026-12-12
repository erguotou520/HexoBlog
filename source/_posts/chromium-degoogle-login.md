---
title: 给 Chromium 拆掉 Google 登录：自建账号体系的三个坑和修复
s: chromium-degoogle-login
date: 2026-12-12 17:00:00
# cover:
tags:
  - 我开发的
  - Chromium
  - Cloudflare
  - Bun
---

前一阵在给自家 Chromium 分支做 Phase 3：把 Google 登录整套拆掉，换成自己写的账号体系（注册、登录、书签同步），UI 全部保留 Chromium 原生。这一篇记录这阶段踩的三个坑：一个崩在 Chromium 自己的 `CHECK` 上，一个栽在 Cloudflare 免费证书的覆盖范围上，还有一个藏在一行 `instanceof` 里，让所有登录都悄悄返回 401。

<!-- more -->

## 一、背景：拆掉 Google 登录，换成什么

先交代下要做的事。Chromium 里 Google 账号相关的代码是一整张网：sign-in、identity、OAuth2 token service、系统 AccountManager 回调、首启欢迎页里的"登录 Google 账号"……Phase 3 的目标是把这张网整体换掉：

- 浏览器内新增 `chrome://user` 页面：注册、登录、查看同步状态、手动触发同步；
- 账号逻辑全部走自建服务端：Cloudflare Worker + D1。注册时用 `PBKDF2-SHA256` 60 万轮派生 verifier 落库，登录发 JWT，书签数据 `AES-256-GCM` 加密后按设备同步，多设备 last-write-wins；
- Chromium 的 UI、地址栏、渲染一律不动，只换账号这一层。

客户端是 C++，嵌在 Chromium 里（账号存储 + 同步客户端 + WebUI 页面）；服务端是 Worker。两端的契约先写死：注册/登录的字段格式、checksum、加密参数，C++ 侧配了一组单元测试和服务端对齐。

这部分很顺。坑从"装到真机跑起来"才开始。

## 二、坑 1：首启 12 秒必崩，崩在 Chromium 自己的 CHECK 上

**症状**：APK 装进 Android 设备，冷启动，每次都在 12~13 秒左右必崩，tombstone 里是：

```text
FATAL: ... profile_oauth2_token_service_delegate_android.cc:256
Check failed: fire_refresh_token_loaded_ != RT_LOAD_NOT_START.
```

必现、时间点固定——说明不是内存踩坏，是有一条确定性代码路径撞上了 Chromium 的不变量检查。

**排查**：这条 `CHECK` 是 stock 代码（我们没动过那个文件），它守护的不变量很直白：delegate 的 `fire_refresh_token_loaded_` 状态不能还停在初始值 `RT_LOAD_NOT_START`——也就是说，**token service 的 credentials 必须被加载过一次**。系统 AccountManager 的回调会在首启后固定时间触发一次 seed 路径，走到这里时如果 credentials 从没加载过，就直接 CHECK 死。

那 credentials 是谁加载的？在 stock 代码里，Android 生产路径唯一的一次 `LoadCredentials` 调用，藏在 `primary_account_manager` 的构造函数尾部。而 Phase 3 拆 Google 登录时，我把这个文件从 969 行 stub 成了 197 行——**顺手把构造函数尾部那两行删掉了**。stub 完编译通过、单测通过，因为删掉一次调用不会让编译失败，只是让一个状态变量永远停在初始值，要等真机首启 12 秒后才炸出来。

**修复**：把那两行恢复回来（`Observe(token_service_)` + `LoadCredentials(...)`），旁边加注释标记是有意保留的 stock 调用，防止以后整理代码时再被删掉。注意：**没有弱化那条 `CHECK`**——它是 Chromium 的合法不变量，错的是我们的调用方。

**验证**：重新打包装机，冷启动观察 90 秒：零 tombstone，进程稳定存活，首启欢迎页流程正常。

这个坑的教训：**stub 一个大 stock 文件时，别只看"我留下的部分能不能编译"，要对 HEAD 逐行过一遍被删掉的调用里有没有"副作用型"的**——注册 observer、加载状态、初始化回调，这类调用删掉不报错，只会在运行时某个不变量检查处兑现。

## 三、坑 2：二级子域在 CF 免费计划下永远没有证书

账号服务端放在 Cloudflare Worker 上，域名用的是自己手里的一级域名，一开始服务挂在 `chrome.auth.erguotou.me` 上——注意这是**二级**子域。

**症状**：DNS 解析正常、Worker 也部署好了，但浏览器一访问就是证书错误，后台看证书始终不签发。

**排查**：先以为是"传播中"，等了半天没动静。后来翻文档才确认，这是**计划限制，不是延迟**：CF 免费计划的 Universal SSL 在 full setup 下只覆盖**根域 + 一级子域**，二级子域（`chrome.auth.xxx.com` 这种）永远轮不到自动证书；想覆盖它得开 Total TLS，而免费计划没有这个能力，ACM 那边直接以 1450 拒绝。

**修复**：干脆把服务迁到一级子域 `auth.erguotou.me`——建一条 proxied A 记录，**不到 1 分钟证书就签出来了**（Universal SSL 本来就覆盖一级子域，之前只是没用对域名层级）。Worker 触发路由加上新域，旧域留作过渡，之后再清理。

教训：CF 免费证书的覆盖范围是"**根域 + 一级子域**"，规划多级子域架构之前，先算清楚证书够不够。

## 四、坑 3：所有登录都 401，凶手是一个 `instanceof`

域名迁好，跑端到端测试：注册 201 正常，一登录，**所有用户全部 401**——包括刚注册、密码肯定对的那个。

**症状**：

- 注册 201，数据库里 verifier 确实写进去了；
- 登录 401；
- 更诡异的：凡是同步过书签数据的用户，拉书签直接 500。

**排查**：登录比对是常量时间比较 `constantTimeEqual(user.verifier, v.verifier)`，里面有一道类型守卫：两边都必须是 `Uint8Array` 才进比较，否则直接判不等。注册链路里 verifier 一直是 `Uint8Array`（PBKDF2 的产物），没毛病。那登录时从 D1 读回来的 `user.verifier` 呢？

打印类型一看：**是个 plain `Array`**。D1 的 `BLOB` 列写进去是 `Uint8Array`，读回来却被驱动默默转成了普通数组。于是 `instanceof Uint8Array` 恒 false → 所有比对恒不等 → 全量 401。

500 那条同理：同步取数时 `bytesToB64(row.payload)` 内部调 `.subarray`，plain `Array` 没有这个方法，直接 `TypeError`。

**修复**：不动那道类型守卫（常量时间比较的守卫是有意义的），在 **D1 读边界**做一次性归一：

```js
// db.js：所有从 D1 读回 BLOB 的出口处，统一归一类型
if (r && r.verifier) r.verifier = Uint8Array.from(r.verifier);
if (r && r.payload)  r.payload  = Uint8Array.from(r.payload);
```

两行，单点覆盖全部消费方。

**验证**：重新部署后 10 项端到端全绿：未登录 401 / 注册 201 / 登录 200 带 JWT / me 200 / 同步 GET 空 / PUT / GET 回读一致 / 错密码 401 / 重复注册 409 / 不存在用户 404。

教训：**跨存储边界的二进制数据，在出口处统一归一类型**。"写进去是什么类型"和"读回来是什么类型"是两回事，驱动会在中间默默转一次；`instanceof` 守卫本身没错，错的是假设读回来的还是原类型。

## 五、当前进展

- **服务端**：`auth.erguotou.me` 全绿，注册 / 登录 / 书签同步端到端 10/10 通过；
- **Android 端**：崩溃修复后回归全过（零 tombstone、首启流程正常），浏览器内 `chrome://user` 页面的真机账号端到端在收尾；
- **Windows 端**：同一套 C++ 客户端，正在构建验证。

## 总结

三个坑，三种味道：

| 坑 | 根因 | 味道 |
|---|---|---|
| 首启必崩 | stub stock 文件时删掉了唯一一次 `LoadCredentials`，状态停在初始值，撞上 stock `CHECK` | 编译和单测都拦不住的"删除型"回归 |
| 证书不签发 | 免费计划 Universal SSL 只覆盖根域 + 一级子域，服务却挂在了二级子域 | 计划限制被误判成"传播中"，白等半天 |
| 全量 401 | D1 `BLOB` 读回是 plain `Array`，`instanceof Uint8Array` 守卫恒 false | 跨存储边界的类型漂移，错误藏在静默分支里 |

共同点都是**静默失败**：删调用不报编译错、不签发证书不报 DNS 错、类型漂移不报运行时错——全都要等真机、真实流量来兑现。

记录下来，希望对大家有所帮助。
