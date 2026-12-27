# BiliStage · 哔哩星幕

**用 Rust + CPUI + Vite + Three.js 实现的 3D 哔哩哔哩桌面客户端（Windows）**  
原生 CPU 渲染外壳负责掌控，独立的 WebView2 3D 舞台负责把 B 站视频搬进一座漂浮在星轨上的「曲面巨幕放映厅」。

![BiliStage 总览（探索模式）](shots/00-overview-explore.jpg)

> 关于总览图：WebView2 舞台是独立的原生子窗口，Windows 的 `PrintWindow` 捕获不到它的画面，因此总览图是**同尺寸的 CPUI 原生窗口截图 + 该区域内真实 3D 舞台截图**的拼接示意图（均为本机实拍）。两张原图分别见 [`shots/10-cpui-native-shell.png`](shots/10-cpui-native-shell.png) 与 [`shots/01-stage-explore.png`](shots/01-stage-explore.png)。

---

## 亮点

| 模块 | 能力 |
| --- | --- |
| **双层架构** | CPUI 原生壳（侧栏 / 顶栏 / 播放条 / 收藏 / 历史 / 搜索 / 设置）+ 独立 WebView2 舞台子进程（Vite + Three.js），二者通过本地 axum 服务的 WebSocket Hub 双向同步 |
| **3D 星轨画廊** | 星空电视主视觉、行星轨道、3D 环形展开的封面卡片、UnrealBloom 辉光、星云与星尘；左键旋转/滚轮切换/点击中央卡片进入放映厅 |
| **3D 曲面放映厅** | 视频贴图实时贴到带弧度的曲面巨幕上：自定义 GLSL（曲面弯曲、边缘霓虹、投影光束、浮尘粒子、底部倒影网格）+ Bloom；真实播放 B 站 720P MP4，支持暂停、拖动、音量、静音、曲屏/平面、弹幕、沉浸、自动连播 |
| **3D 弹幕层** | 抓取视频热门评论，用 9 条固定泳道在前景漂浮滚动；统一速度、字号自适应、防追尾、防重叠 |
| **原生 CPUI 控制台** | 纯 CPU 立即模式 GUI（`cpui 0.4.3`）：侧栏 9 大分区 + 我的收藏 / 观看历史 / 设置，顶栏搜索与刷新，底部播放条与舞台播放状态实时同步；Logo、封面占位与星空电视主视觉由 Canvas 手绘 |
| **B 站能力** | 热门 / 排行榜（9 分区）、WBI 签名搜索（分页、标题高亮清理）、视频详情与分 P、HTML5 720P 播放地址、相关推荐、热门评论；匿名指纹 `buvid3/buvid4` 与可选 `SESSDATA` |
| **本地媒体网关** | `/api/img` 图片缩放转码 + 内存缓存（失败自动回退原图）；`/api/media` 视频代理透传 `Range`（206 / Content-Range），WebView2 与浏览器可直接拖动进度 |
| **本地持久化** | 收藏、观看历史（最多 60 条、续播进度）、设置（画质 / 自动旋转 / 弹幕 / 音量 / SESSDATA）写入 `state.json`；退出重启后仍在 |
| **独立网页版** | `bili-stage --web` 只启动本地服务，浏览器访问 `http://127.0.0.1:{port}/?standalone=1`，获得完整 3D 舞台 + 内置 Web 外壳（搜索 / 收藏 / 历史 / 设置面板） |
| **单文件分发** | `build.rs` 把 Vite 构建产物内嵌进 exe，发布目录只需 `bili-stage.exe`；所有运行数据落在自身目录（`data/ logs/ tmp/`），不写 C 盘临时目录 |

---

## 截图

| 探索模式：3D 星轨画廊 | 放映厅：3D 曲面巨幕 + 弹幕 |
| --- | --- |
| ![舞台-探索](shots/01-stage-explore.png) | ![舞台-放映厅](shots/02-stage-cinema.png) |

| CPUI 原生壳：设置页 | CPUI 原生壳：搜索页（WBI 真实结果） |
| --- | --- |
| ![设置](shots/03-cpui-settings.png) | ![搜索](shots/04-cpui-search.png) |

| CPUI 原生壳：观看历史（进度续播） | CPUI 原生壳：我的收藏 |
| --- | --- |
| ![历史](shots/05-cpui-history.png) | ![收藏](shots/06-cpui-favorites.png) |

| 独立网页版：探索 | 独立网页版：设置面板 |
| --- | --- |
| ![网页版-探索](shots/07-standalone-explore.png) | ![网页版-设置](shots/08-standalone-settings.png) |

![独立网页版：搜索面板](shots/09-standalone-search.png)

---

## 快速开始

### 直接运行发布版

1. 解压 `dist/BiliStage-1.0.0-win64.zip` 到任意目录（例如 `D:\Apps\BiliStage`）。
2. 双击 `bili-stage.exe`。首次启动会在 exe 同级创建 `data\`、`logs\`、`tmp\`。
3. 环境要求：Windows 10 1809+ / Windows 11 x64、**WebView2 Runtime**（Win11 自带；Win10 可安装 Evergreen Runtime）。
4. 需要联网访问 B 站公开 Web 接口与视频 CDN。

> 首次启动若 Windows Defender 提示未知发布者，是因为本地构建的 exe 没有代码签名，选择「仍要运行」即可。

### 从源码构建

前置：Rust ≥ 1.89（edition 2024）、Node.js ≥ 20（开发使用 v22）、PowerShell 7。

```powershell
# 一键：Vite 构建 → cargo test --lib → cargo build --release → dist 打包与 zip
pwsh -File scripts\build.ps1
```

产物：

- `target\release\bili-stage.exe`（约 9.8 MB，已内嵌 `web\dist` 与图标）
- `dist\BiliStage\`（`bili-stage.exe` + `README.md` + `LICENSE`）
- `dist\BiliStage-1.0.0-win64.zip`（约 4.6 MB）

脚本会自动把 `TEMP/TMP`、npm 缓存与 Cargo target 目录都指向项目内，**不会向 C 盘写临时文件**。

---

## 使用说明

### 1. 原生壳（CPUI 主窗口）

- **侧栏**：发现 3D、3D 放映厅（带「播放中」徽标）、9 个内容分区（热门、全站排行、动画、音乐、游戏、知识、数码、影视、美食）、我的收藏、观看历史、设置。底部显示 `3D 舞台在线 / WebView2 · Vite · Three.js`。
- **顶栏**：当前页面标题与副标题、搜索框（回车或点「搜索」调用 WBI 搜索）、`3D 舞台在线` 状态、`刷新`、`沉浸 3D`。
- **播放条**：当前视频封面与标题、UP 主与清晰度、上一首 / 暂停播放 / 下一首、进度条与时间、收藏（♥）、在浏览器打开当前视频、沉浸 3D。舞台播放时，暂停、进度、时长、视频切换、收藏状态都会实时回传到这条播放条。
- **页面切换**：离开「发现 3D / 3D 放映厅」进入搜索、收藏、历史、设置时，舞台会自动暂停并隐藏；返回时从上次进度继续播放。

### 2. 3D 星轨画廊（探索模式）

- 鼠标左键拖拽旋转星轨转盘，滚轮 / `←` `→` 切换卡片，`Enter` / `Space` 或点击中央卡片 / 「进入 3D 放映厅」进入放映厅。
- 静止 5 秒后自动把下一张卡片转到中央（可在设置中关闭「自动环绕星轨」）。
- 「换一批」重新拉取当前分区；切换分区会重新加载对应热门/排行榜数据。

### 3. 3D 曲面放映厅

- 点击封面进入后自动解析并播放（匿名最高 720P 单文件 MP4，经本地 `/api/media` 代理）。
- 进度会周期性回传到后端并写入观看历史，下次「继续播放」从上次位置接着看。
- 播放结束会按队列自动连播（队列来自进入放映厅时的列表）；不可播放的视频会 toast 提示并自动跳到下一个。
- 快捷键：

| 按键 | 作用 |
| --- | --- |
| `Space` | 播放 / 暂停 |
| `←` / `→` | 快退 / 快进 5 秒 |
| `↑` / `↓` | 音量 +5% / -5% |
| `M` | 静音切换 |
| `C` | 曲面屏 / 平面屏切换 |
| `D` | 弹幕开 / 关 |
| `F` | 进入 / 退出沉浸 3D |
| `Esc` | 退出沉浸；否则返回星轨画廊 |

- 进入沉浸模式时 CPUI 把舞台窗口扩展到整个主窗口客户区；按 `Esc` 或点舞台右上角「退出沉浸」恢复。

### 4. 原生页面

- **搜索**：顶栏输入关键词，WBI 签名分页（每页 20 条），显示约结果总数与页码，可翻页、直接「3D 播放」。
- **我的收藏 / 观看历史**：卡片显示真实封面、UP、播放/弹幕统计、分区、进度；支持「3D 播放 / 继续播放」、单项删除与两步确认清空。
- **设置**：账号登录态（SESSDATA 输入 / 清除，只显示尾号）、3D 舞台（渲染画质 极致/均衡/省电、自动环绕星轨、3D 放映厅弹幕、重载 3D 舞台、在浏览器打开 3D 网页版）与关于信息。

### 5. 独立网页版（无需 CPUI 窗口）

```powershell
# 只启动本地服务
.\target\release\bili-stage.exe --web --port 17860
# 浏览器打开：
#   http://127.0.0.1:17860/?standalone=1
```

网页版包含完整的 3D 舞台（与客户端内完全同源）和一套内置的星空玻璃拟态外壳：侧栏导航、顶栏搜索、播放条、搜索/收藏/历史/设置面板，与桌面客户端共享同一份后端状态和缓存。

---

## 架构总览

```
┌──────────────────────────────────────────────────────────────────────────┐
│                        bili-stage.exe（主进程）                            │
│                                                                          │
│  ┌────────────────────────┐   UiEvent (mpsc)   ┌──────────────────────┐  │
│  │  CPUI 原生壳（CPU 渲染） │ ◄──────────────── │  Backend (Arc<Backend>)│  │
│  │  winit 窗口 1380×860    │ ────────────────► │  · BiliClient (reqwest│  │
│  │  ui.rs / app.rs         │  hub.send(JSON)   │    + WBI + Cookie)    │  │
│  │  侧栏/顶栏/播放条/页面    │                   │  · StateStore 持久化   │  │
│  └───────────┬────────────┘                   │  · 缓存 / 图片缩放      │  │
│              │ 启动子进程 + layout.txt           │  · axum HTTP + WS Hub │  │
│              │ 对齐舞台窗口 + 转发 --owner        └──────────┬───────────┘  │
│  ┌───────────▼────────────┐                               │ 127.0.0.1:随机端口
│  │ stage-host（子进程）     │                               │              │
│  │ 无边框 winit + wry/      │                               │              │
│  │ WebView2；按主窗口客户区  │                               │              │
│  │ 减 insets 对齐舞台矩形    │                               │              │
│  └───────────┬────────────┘                               │              │
└──────────────┼────────────────────────────────────────────┼──────────────┘
               │ 加载 http://127.0.0.1:{port}/?embed=1      │
               ▼                                            ▼
        ┌────────────────────────────────────────────────────────────┐
        │  Vite + Three.js 3D 舞台（WebGL2 / EffectComposer / Bloom）  │
        │  StageApp：ExploreScene · CinemaScene · Overlay · Danmaku    │
        │  通过 WebSocket /ws 收发协议消息；REST 拉取 feed/search/state  │
        └────────────────────────────────────────────────────────────┘
```

- **CPUI 原生壳**：`cpui 0.4.3` 纯 CPU 立即模式 GUI，自己绘制所有原生控件、图标与手绘封面占位；`app.rs` 持有状态机（路由、队列、收藏、历史、搜索、设置）并与后端和舞台通信。
- **3D 舞台**：独立子进程避免 CPUI 与 WebView2 事件循环互相阻塞；舞台窗口由主窗口拥有（`--owner <hwnd>`），`stage_host.rs` 读取 `layout.txt` 的 insets 并换算 DPI 后把 WebView2 精确覆盖到主窗口客户区的舞台区域。
- **本地服务**：axum 同时托管 REST API、`/ws` 与静态前端；静态资源在 debug 下优先磁盘 `web/dist`（配合 Vite HMR），release 下使用 `build.rs` 内嵌的 `EMBEDDED_ASSETS`。
- **状态同步**：收藏、历史、设置由后端 `state.json` 统一持久化；舞台播放状态经 WS 广播给 CPUI；CPUI 的按钮则把 `open_video` / `command` / `layout` / `settings` 消息经 `hub.send` 广播给舞台。

更详细的设计与模块说明见 [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)，完整 REST/WS 协议见 [`docs/API.md`](docs/API.md)。

---

## 命令行参数与环境变量

```
bili-stage                       启动桌面客户端（CPUI 原生壳 + 3D 舞台）
bili-stage --web [--port N]      只启动本地服务（默认端口 17860，0 表示系统分配）
bili-stage --stage-host --owner <hwnd> --port <port> --data-dir <dir> [--title ...] [--devtools]
                                 内部使用：3D 舞台 WebView2 宿主子进程
bili-stage --help                显示帮助
```

| 环境变量 | 说明 |
| --- | --- |
| `BILISTAGE_DATA_DIR` | 覆盖数据目录（默认：debug 为 `.runtime/data`；release 为 exe 同级 `data`） |
| `BILISTAGE_WEB_DIST` | 显式指定磁盘前端目录（release 下也会优先使用它，方便替换皮肤/调试前端） |
| `BILISTAGE_START_ROUTE` | 启动时直达某页：`explore` / `watch` / `search` / `favorites` / `history` / `settings`（QA/截图用） |
| `BILISTAGE_START_QUERY` | 配合 `BILISTAGE_START_ROUTE=search` 指定初始关键词（默认「原神」） |
| `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` | 传给 WebView2 的附加参数，例如 `--remote-debugging-port=9229` 便于 CDP 调试 |
| `BILISTAGE_BACKEND` | 仅 Vite 开发服务器使用：反代目标（默认 `http://127.0.0.1:17860`） |

数据目录结构（debug 为 `.runtime/`，release 为 exe 同级）：

```
data/
  state.json      收藏、历史、设置（含 SESSDATA，明文保存，请勿分享给他人）
  layout.txt      舞台窗口边距（CPUI 写入，stage-host 读取）
  webview2/       WebView2 用户数据目录（登录态、缓存）
logs/
  app.log          主进程日志（本次端口、错误）
  stage-host.log   舞台子进程 stderr
tmp/             WebView2 与运行期临时文件
```

---

## 项目结构

```
bili-stage/
├─ Cargo.toml / Cargo.lock / build.rs        # Rust 工程与资源内嵌/图标构建脚本
├─ assets/                                   # 应用图标 (ico/png)
├─ src/
│  ├─ main.rs        入口：日志、CLI、数据目录、启动 CPUI 或 --web / --stage-host
│  ├─ app.rs         CPUI 应用状态机：路由、队列、收藏、历史、搜索、设置、舞台消息桥接
│  ├─ ui.rs          CPUI 界面：侧栏、顶栏、播放条、各原生页面、Canvas 手绘
│  ├─ protocol.rs    REST/WS 共享数据结构与 9 个内容分区定义
│  ├─ bili.rs        B 站 Web API 客户端：WBI 签名、Cookie、playurl、评论、相关推荐…
│  ├─ backend.rs     Backend：缓存、状态、设置、图片缩放、Hub 广播、UiEvent
│  ├─ server.rs      axum 路由：REST、/ws、/api/img、/api/media(Range)、静态资源
│  ├─ stage.rs       主进程侧舞台管理器：启动/停止 stage-host、环境与日志
│  └─ stage_host.rs  子进程：无边框 winit + wry(WebView2)，DPI 对齐主窗口舞台矩形
├─ web/
│  ├─ index.html / vite.config.ts / tsconfig.json / package.json
│  └─ src/
│     ├─ app.ts      StageApp 总控：模式切换、WS 协议、数据流、快捷键、toast
│     ├─ three/
│     │  ├─ engine.ts        WebGLRenderer + EffectComposer + Bloom + 画质档位/自适应
│     │  ├─ common.ts        贴图加载、封面圆角、星尘、渐变等共享工具
│     │  ├─ ExploreScene.ts  3D 星轨画廊（电视主视觉、轨道、卡片、星云）
│     │  └─ CinemaScene.ts   3D 曲面放映厅（曲面巨幕 Shader、光束、倒影、视频播放）
│     ├─ ui/
│     │  ├─ overlay.ts       舞台 DOM 叠加层（标题、按钮、进度条、音量、曲屏/弹幕开关）
│     │  └─ shell.ts         独立网页版外框（导航、搜索、收藏、历史、设置面板）
│     ├─ danmaku.ts          3D 弹幕控制器（泳道、字号、防追尾）
│     ├─ api.ts / types.ts / icons.ts / main.ts / styles.css
│     └─ dist/               Vite 构建输出（被 build.rs 内嵌进 exe）
├─ scripts/
│  ├─ build.ps1   一键构建：前端 → 测试 → release → dist/zip
│  ├─ dev.ps1     开发模式：--web 后端 + Vite HMR（浏览器体验独立网页版）
│  └─ run.ps1     启动桌面客户端 / 发布版 / --web 模式（可直达指定页面）
├─ docs/
│  ├─ ARCHITECTURE.md  架构、渲染管线与关键实现说明
│  └─ API.md           REST 与 WebSocket 协议参考
├─ shots/         本机真实截图（README / 文档引用）
├─ dist/          打包产物（BiliStage\ 与 BiliStage-1.0.0-win64.zip）
├─ .runtime/      仅开发期：data / logs / tmp / npm-cache / webview2（已 gitignore）
└─ README.md / LICENSE
```

---

## 开发与测试

```powershell
# 1) 安装前端依赖 + 构建（产物在 web\dist，被 build.rs 内嵌）
cd web; npm ci; npm run build

# 2) Rust 单元测试（WBI 签名、URL 编码、状态存储、协议、Hub 连接边界等）
cargo test --lib

# 3) debug 构建并启动桌面客户端（数据目录 .runtime\data）
pwsh -File scripts\run.ps1

# 4) 开发模式：Rust --web + Vite HMR，浏览器打开独立网页版
pwsh -File scripts\dev.ps1

# 5) 发布打包
pwsh -File scripts\build.ps1
```

注意：

- `build.rs` 监听的是 `web/dist` 目录本身；若只替换了 `web/dist/assets` 内同名文件导致 Cargo 没触发重编，执行 `cargo clean -p bili-stage` 或 `cargo build --release` 前 touch `web/dist` 即可。
- 仓库默认不跟踪 `web/dist` 与 `dist/`；克隆后先 `npm run build` 再 `cargo build`（内嵌资源表在无 `web/dist` 时为空，运行时仍有磁盘前端回退）。
- 没有 Rust 工具链时直接运行 `dist\BiliStage-1.0.0-win64.zip` 里的 exe 即可。

---

## 数据与隐私

- 收藏、历史、设置只保存在本机数据目录的 `state.json`，不上传任何自建服务器；没有遥测与账号体系。
- 填入的 `SESSDATA` 以**明文**存放在 `state.json` 中，仅用于向 `*.bilibili.com` 发起请求时附带 Cookie；REST `/api/settings` 与 `/api/state` 只返回 `sessdata_set` 与尾号 6 位。共享机器上建议不要保存，或使用后点「清除」。
- 应用只允许通过 `/api/img`、`/api/media` 代理白名单内的 B 站/CDN 域名（`hdslb.com`、`bilibili.com`、`bilivideo.com`、`bilivideo.cn`、`biliapi.net`、`biliapi.com`、`akamaized.net`、`szbdyd.com`、`biliimg.com` 及其子域，仅 http/https），避免被当成任意 URL 代理。
- 本地服务监听 `127.0.0.1` 随机端口；`--web` 默认监听 `127.0.0.1:17860`。

---

## 已知限制与排错

- **清晰度**：匿名使用 `platform=html5&high_quality=1` 单文件 MP4，实测稳定 720P；填写 `SESSDATA` 后上游若返回更高清晰度会自动采用，但 html5 接口通常仍以 720P 为上限，1080P+ 分离流（DASH/HEVC/AV1）不在当前版本范围。
- **内容范围**：只使用 B 站公开 Web 接口，不提供直播、登录扫码、投稿、投币、评论发送等功能；部分视频（地区限制、付费、互动视频、纯番剧）可能拿不到 playurl，此时舞台会 toast 提示并跳到下一个。
- **舞台区域全黑（仅截图时）**：CPUI 是独立窗口，WebView2 是它拥有的另一个原生子窗口，`PrintWindow` 截图中间会是黑的，这是截图 API 的限制，实际显示正常（见 `shots/10-cpui-native-shell.png` 与各舞台截图）。
- **WebView2 缺失**：启动后舞台区域显示「3D 舞台启动中」，可点「在浏览器打开 3D 网页版」退化为独立网页版；安装 WebView2 Evergreen Runtime 后即可恢复。
- **搜索为空**：请确认网络能访问 `api.bilibili.com`，以及系统时间准确（WBI 签名使用本机时间）；可在设置中「重载 3D 舞台」或重启应用重试。
- **端口占用**：`--web` 默认 17860，被占用时加 `--port 0` 或换端口；桌面模式始终使用随机空闲端口，无需配置。

---

## 声明

- 本项目仅为个人学习与技术演示用途，与哔哩哔哩（bilibili）官方无关，未获官方授权或认可。
- 所有视频、封面、评论等内容与商标版权归原作者及哔哩哔哩所有；应用不存储、不分发任何视频内容，仅作为本地客户端请求公开接口并播放。
- 请勿将本项目用于商业用途或大规模抓取；因使用产生的任何问题由使用者自行承担。

## License

[MIT](LICENSE)