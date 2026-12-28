# BiliStage 架构说明

本文说明 BiliStage 的进程模型、窗口与几何同步、Rust 后端模块、Three.js 渲染管线、状态同步机制和关键实现细节。协议字段级参考见 [`API.md`](API.md)。

---

## 1. 设计目标与约束

1. **必须用 Rust + CPUI 做原生客户端外壳**：`cpui 0.4.3` 是一个纯 CPU 立即模式 GUI 框架（winit + 自绘光栅化，不使用 WebView）。所有侧栏、顶栏、播放条、列表、设置页都由 CPUI 绘制。
2. **必须有 3D 效果**：使用 Vite + Three.js 实现 WebGL2 的 3D 星轨画廊与 3D 曲面放映厅。
3. **两者都要真实可用**：视频能播放、能拖动、能暂停、能写历史；搜索走真实的 B 站 WBI 接口；收藏/历史/设置本地持久化。
4. **不向 C 盘临时目录写文件**：无论开发脚本还是运行时，`TEMP/TMP`、npm 缓存、Cargo target、WebView2 用户数据都落在项目目录或 exe 同级目录。

由此得出核心架构：**CPUI 主进程 + 同 exe 的 `--stage-host` 子进程 + 本地 axum 服务（REST + WS Hub + 静态托管）**。

---

## 2. 进程与模块

| 进程 / 模块 | 位置 | 职责 |
| --- | --- | --- |
| 主进程 `bili-stage.exe` | `src/main.rs` | 解析 CLI、准备运行目录与日志、启动 Tokio 运行时 + axum 服务，然后进入 CPUI 事件循环；`--web` 模式只保留服务；`--stage-host` 模式进入舞台宿主 |
| CPUI 原生壳 | `src/app.rs`、`src/ui.rs` | `app.rs` 为状态机（路由、全部分区与当前展开的主分区组 `zone_expanded`、队列、收藏、历史、搜索、设置、舞台消息处理）；`ui.rs` 为立即模式界面与 Canvas 手绘（Logo、封面占位、星空电视） |
| 舞台管理（父进程侧） | `src/stage.rs` | 找到主窗口句柄后以 `--stage-host --owner <hwnd> --port <port> --data-dir <dir>` 拉起子进程；维护显隐、布局文件 `layout.txt`、退出重试（最多 4 次） |
| 舞台宿主（子进程） | `src/stage_host.rs` | 创建无边框、拥有者为主窗口、跳过任务栏的 winit 窗口（`no_redirection_bitmap` 避免 DWM 重定向带来的闪烁）；内嵌 wry/WebView2 加载 `http://127.0.0.1:{port}/?embed=1` |
| B 站客户端 | `src/bili.rs` | reqwest 客户端（rustls）+ 独立媒体客户端 `media_http`、匿名指纹（`buvid3/buvid4`）、WBI 签名、Cookie（`SESSDATA`）、热门/排行/分区近期热门 `newlist_rank`/分区投稿 `newlist`/二级分区降级链 `zone_feed`/搜索/详情/playurl（UGC + PGC 回退、备用 CDN、试看标注）/相关推荐/评论/标签/账号 |
| 后端聚合 | `src/backend.rs` | 持有 `BiliClient`、`StateStore`、feed 缓存（TTL 180 秒，空结果不缓存，网络失败退回旧缓存）、图片内存缓存、`Hub` 客户端集合、`UiEvent` 通道（通知 CPUI） |
| HTTP/WS 服务 | `src/server.rs` | axum 路由：REST API、`/ws`、`/api/img`、`/api/media`、静态前端（debug 磁盘优先 / release 内嵌优先）、CORS |
| 持久化 | `src/store.rs` | `state.json` 原子写入（写 `.tmp` 再 rename），收藏、历史（最多 60 条）、设置 |
| 共享模型 | `src/protocol.rs` | `VideoCard`、`FeedResponse`、`PlayInfo`、`Settings`、`StateSnapshot` 等 REST/WS 数据结构，全量内容分区表 `CATEGORIES`（23 个主入口 + 128 个二级分区，`SubZone` / `CategoryInfo`）、`category_info()` 与 `category_groups()`（供 `/api/categories`） |

### 主进程内部的数据流

```
CPUI 事件循环（ui.rs 每帧）
   │  读取 Update / Action
   ▼
BiliApp（app.rs）
   ├─ hub.send(json) ──────────────► stage-host WebView2（经 /ws）
   ├─ backend.xxx().await（Tokio）──► B 站 Web API / 缓存 / state.json
   │                                  │
   │                                  └─ notify_ui(UiEvent) ─► mpsc ─► BiliApp 轮询消费
   └─ stage.tick() ───────────────► 子进程与窗口显隐 / layout.txt
```

- **CPUI → 后端**：所有耗时操作通过 `Backend` 的 async 方法执行，结果经 `UiEvent` 通道回到界面线程，界面不阻塞。
- **CPUI → 舞台**：`hub.send(Value)` 向所有已连接的 WebSocket 客户端广播（正常只有舞台子进程；独立网页版/调试客户端也会收到）。
- **舞台 → CPUI**：`/ws` 收到舞台文本帧后 `notify_ui(UiEvent::Stage(v))`；连接数从 0→1 时通知 `StageConnected`，1→0 时通知 `StageDisconnected`。

---

## 3. 启动时序

1. `main.rs` 解析参数，解析数据目录（`BILISTAGE_DATA_DIR` → debug `.runtime/data` → release `exe同级/data`）。
2. `prepare_runtime_dirs` 创建 `data / logs / tmp`，把进程级 `TEMP/TMP` 指向 `tmp`；`app.log` 记录本次启动与端口。
3. 初始化 `BiliClient`、`StateStore`、`Backend`；`warmup()` 注入已保存的 SESSDATA、后台预热账号信息与热门/全站排行缓存。
4. `server::serve(backend, "127.0.0.1:0")` 绑定随机空闲端口并启动 axum。
5. 构造 `BiliApp`，CPUI 窗口以逻辑尺寸 1380×860（最小 1100×700）启动，标题 `BiliStage · 哔哩星幕`。
6. 收到 `started` 后：`stage.tick()` 查找主窗口句柄并拉起 `stage-host`；子进程创建 WebView2，加载 `/?embed=1&host=webview2`。
7. 舞台 JS 建立 `/ws` 连接，发送 `stage_ready`；CPUI 收到后把当前设置与路由推给舞台（`settings`、`route` / `open_video`），然后按当前路由同步舞台窗口显隐。
8. 用户可以立即操作原生壳；探索/放映厅路由下舞台窗口可见并覆盖在客户区中间。

---

## 4. 窗口几何与 DPI 同步

舞台宿主窗口不是铺满屏幕，而是精确对齐 CPUI 主窗口客户区中「去掉侧栏、顶栏、播放条」后的区域：

- 逻辑边距常量：`SIDEBAR_W = 232`、`TOPBAR_H = 64`、`PLAYERBAR_H = 86`、右侧 0。
- CPUI 把当前布局写入 `{data_dir}/layout.txt`：
  - 普通模式：`232, 64, 0, 86`
  - 沉浸模式：`0,0,0,0`（舞台窗口覆盖整个客户区，包括侧栏/顶栏/播放条）
- `stage-host` 在 `about_to_wait` 中每 16ms 调用 `sync_geometry()`：
  1. `GetClientRect(owner)` 取主窗口客户区尺寸，`ClientToScreen` 取客户区原点；
  2. `GetDpiForWindow(owner) / 96.0` 得到缩放因子（本机 150% 即 1.5）；
  3. insets × scale 换算为物理像素，舞台矩形 = 客户区减去 insets；
  4. 位置/尺寸变化时 `request_inner_size` + `set_outer_position` + `webview.set_bounds`，并记录 `last_geom / last_insets` 避免重复设置。

窗口样式要点（`WindowAttributesExtWindows`）：

- `with_owner_window(owner)`：从属于主窗口，保持在主窗口之上、不抢占任务栏；
- `with_skip_taskbar(true)`：不在任务栏出现第二个图标；
- `with_no_redirection_bitmap(true)`：关闭 DWM 重定向位图，减少高 DPI 下的模糊与闪烁；
- 无边框（`with_decorations(false)`），背景色 `#070811` 与舞台底色一致。

显隐由父进程控制：当路由为「发现 3D / 3D 放映厅」且舞台已连接时显示，进入搜索/收藏/历史/设置时隐藏并暂停播放。

---

## 5. B 站接口与 WBI 签名（`src/bili.rs`）

| 能力 | 上游接口 | 备注 |
| --- | --- | --- |
| 热门 | `/x/web-interface/popular?ps=24&pn=1` | 分区 `popular` |
| 排行榜 | `/x/web-interface/ranking/v2?rid=&type=all` | 覆盖 `all` 与 18 个主分区（rid：0 全站 / 1 动画 / 3 音乐 / 4 游戏 / 5 娱乐 / 11 电视剧 / 23 电影 / 36 知识 / 119 鬼畜 / 129 舞蹈 / 155 时尚 / 160 生活 / 177 纪录片 / 181 影视 / 188 科技 / 211 美食 / 217 动物圈 / 223 汽车 / 234 运动）；番剧 13 / 国创 167 / 资讯 202 无排行榜，返回空、报错或 -400 |
| 分区近期热门 | `/x/web-interface/newlist_rank?search_type=video&view_type=hot_rank&order=click&cate_id=<tid>&page=1&pagesize=24&time_from=YYYYMMDD&time_to=YYYYMMDD` | 与 B 站分区页同源的近期热门流，日期按北京时间（UTC+8）；二级分区优先尝试近 7 天，不足 12 条再试近 30 天；番剧 13 / 国创 167 / 资讯 202 也先试它 |
| 分区投稿流 | `/x/web-interface/newlist?rid=<rid>&type=0&pn=1&ps=<n>` | 二级分区最新投稿；番剧 13 / 国创 167 / 资讯 202 等没有排行榜的主分区空结果时退回最新投稿 |
| 旧分区榜 | `/x/web-interface/ranking/region?rid=<tid>` | 二级分区降级链最后兜底 |
| 搜索 | `/x/web-interface/wbi/search/type?search_type=video&keyword=&page=&page_size=20` | WBI 签名 + `buvid3/buvid4` Cookie；标题中的 `<em class="keyword">` 由 `util::strip_html` 清理 |
| 详情 / 分 P | `/x/web-interface/view?bvid=` | 提取 cid、pages、简介、UP、统计 |
| 播放地址 | `/x/player/playurl?bvid=&cid=&qn=80&fnval=16&fnver=0&fourk=1&otype=json&platform=html5&high_quality=1` | 匿名返回单文件 MP4（`durl[0]`），最多 3 段；同时收集 `backup_url` 备用 CDN；失败/为空时去掉 `fnval` 重试 360P 单文件，仍只有 DASH 时退回单条 AVC 视频流（标注 ` · 无声`） |
| PGC 播放地址 | `/pgc/player/web/playurl?ep_id=&cid=&qn=<qn>&fnval=16&fnver=0&fourk=1&platform=html5&high_quality=1` | 番剧 / 国创 / 电影 / 电视剧 / 纪录片等 PGC 稿件在 `/x/player/playurl` 返回 `-404` 或为空时，先从 `/x/web-interface/view` 的 `data.redirect_url` 解析 `ep_id`，再走此接口（`fnval=16` → 无 `fnval` 单文件 → DASH 兜底）；`qn` 来自 `quality` 偏好（auto/1080→80、720→64、480→32、360→16）；`is_preview=1` 时按试看片段计算时长并在清晰度标签追加 ` · 试看`；DASH 兜底按期望 `qn` 选择 AVC 档位并同步 `quality/quality_label` |
| 相关推荐 | `/x/web-interface/archive/related?bvid=` | 用于队列/相关推荐 |
| 评论 | `/x/v2/reply?type=1&oid=<aid>&sort=2&ps=40` | 取热门评论供 3D 弹幕层 |
| 标签 | `/x/tag/archive/tags?bvid=` | 详情标签 |
| 账号 | `/x/web-interface/nav` | 判断登录态、昵称、头像、等级 |
| 指纹 | `/x/frontend/finger/spi` | 匿名 `buvid3 / buvid4` |

**WBI 签名**（`bili.rs::wbi_sign` / `wbi_encode`）：

1. 从 `/x/web-interface/nav` 返回的 `wbi_img.img_url / sub_url` 取出文件名（去扩展名）拼成原始 key，按固定 64 位置混合表重排得到 32 位 `mixin_key`。
2. 参数字典序排列，过滤 `!'()*` 字符，URL 编码时**保留 RFC 3986 非保留字符 `-._~`**（这是搜索从「code=0 但空结果」修复为正常的关键：`_` 不能编码成 `%5F`）。
3. 追加密钥 `wts` 后拼接 query，计算 `MD5(query + mixin_key)` 作为 `w_rid`。
4. 请求携带 `buvid3/buvid4`（以及已保存的 `SESSDATA`）Cookie。

---

## 6. 本地服务（`src/server.rs`）

- **REST**：见 [`API.md`](API.md)。
- **`/api/img`**：只允许白名单域名；按 `w×h`（64–1280）生成 B 站缩略图后缀，失败回退原图；结果按 `{w}x{h}:{url}` 缓存于内存；响应 `Cache-Control: public, max-age=86400`。
- **`/api/media`**：校验白名单后透传请求的 `Range` 头到上游，把 `206` 与 `Content-Type / Content-Length / Content-Range / Accept-Ranges / ETag / Last-Modified` 回给浏览器，并补齐 `Accept-Ranges: bytes`；流式转发（`Body::from_stream`）不把整个视频读入内存；`Cache-Control: no-store`。容错链：候选直链 = 首选 `u` + `b` 中的备用 CDN（各自 URL 解码、白名单过滤、去重），依次尝试；全部失败且带 `bv` + `seg` 时调用 `Backend::refresh_media_sources` 重新解析一次并去重追加再试；视频流统一使用 `BiliClient::media_http`（连接超时 10s、空闲读取超时 30s、无总超时，`Accept-Encoding: identity`），避免长视频被 25s 总超时掐断。
- **`/ws`**：使用 `WebSocketUpgrade`；注册到 `Hub` 后启动发送任务（`mpsc::UnboundedReceiver<String>` → WS 文本帧），接收到的合法 JSON 文本帧转成 `UiEvent::Stage` 发给 CPUI；断开时注销并只在最后一个客户端离开时通知 `StageDisconnected`。
- **静态资源**：`disk_dist_dir()` 先看 `BILISTAGE_WEB_DIST`，再看 `CARGO_MANIFEST_DIR/web/dist`；**debug 构建**优先磁盘（改前端刷新即生效），**release 构建**默认只用 `build.rs` 内嵌的 `EMBEDDED_ASSETS`；找不到具体文件时回退 `index.html`（SPA），并设置 `immutable` 长缓存（`assets/`）或 `no-cache`。
- **白名单域名**：`hdslb.com`、`bilibili.com`、`bilivideo.com`、`bilivideo.cn`、`biliapi.net`、`biliapi.com`、`akamaized.net`、`szbdyd.com`、`biliimg.com` 及其子域，仅 `http/https`。

---

## 7. 前端 3D 舞台（`web/src`）

### 7.1 StageApp 总控（`app.ts`）

- 依据 URL 参数判定模式：`?embed=1` 为舞台嵌入模式（显示舞台 + 精简叠加层，经 `/ws` 与 CPUI 通信，隐藏 `sh-*` 外壳）；`?standalone=1` 为独立网页版（显示 `StandaloneShell` 导航/顶栏/播放条/面板，不连接 WS，直接用 REST）。
- 持有：`StageEngine`、`ExploreScene`、`CinemaScene`、`ExploreOverlay`（DOM 叠加）、`CinemaOverlay`、`DanmakuController`、`StandaloneShell`（仅独立版）。
- 数据流：启动时 `loadCategories()` → `GET /api/categories` → `shell.setCategories()` 渲染侧栏分区树；`loadFeed(category, refresh)` → `GET /api/feed`（`category` 可为 `popular`、`all`、主分区 id 或 `sub-<tid>`）；`selectCard` → `explore.highlight`；`openCard` → `enterCinema`（`/api/video` 取详情 → `/api/play` 取播放地址 → `CinemaScene.play`）；评论 → `/api/comments` → 解析并送入 `DanmakuController`。
- 轮询/事件：读取 `state` 初始化收藏与历史；播放时定时上报 `/api/progress`（并回传 `playback` 消息给 CPUI）；`favorite` 切换先更新本地与舞台，再 `POST /api/favorites`。
- 快捷键见 README；在输入框或面板打开时让位给输入/关闭面板。

### 7.2 渲染引擎（`three/engine.ts`）

- `WebGLRenderer`（antialias，`powerPreference: high-performance`），`ACESFilmicToneMapping`，`toneMappingExposure` 随场景调整。
- `EffectComposer`：`RenderPass` → `UnrealBloomPass` → `OutputPass`；画质档位控制是否启用 Bloom 与粒子密度。
- 画质档位（设置页可切，持久化到后端）：

| 档位 | 渲染像素比上限 | Bloom | 粒子缩放 |
| --- | --- | --- | --- |
| 极致 `high` | `min(devicePixelRatio, 1.9)` | 开（强） | 1.35 |
| 均衡 `balanced`（默认） | `min(devicePixelRatio, 1.4)` | 开 | 1.0 |
| 省电 `low` | `min(devicePixelRatio, 1.0)` | 关 | 0.55 |

- 监听容器尺寸变化 `resize`，同步 renderer / composer / 场景相机与 uniform。

### 7.3 探索场景 ExploreScene（`three/ExploreScene.ts`）

- 主视觉：Canvas 绘制的星空电视（双天线球体、屏幕渐变、笑脸眼睛）作为 `CanvasTexture` 贴在 3D 电视形状上，外加两层倾斜的行星轨道环（发光点沿轨道运动）和背光晕。
- 画廊：最多 24 张封面卡片沿圆环排布在电视前下方；中央卡片放大发光，两侧渐进缩小、压暗、向后退；贴图圆角处理（`common.ts`），加载失败回退自定义占位封面。
- 环境：背景渐变、星云片、数千星尘粒子、Bloom；相机轻微呼吸/视差，卡片旋转带阻尼缓动。
- 交互：拖拽旋转、滚轮切换、左右箭头、自动环绕（5 秒无操作切到下一张，设置可关）；`highlight(index)` / `next()` / `prev()` / `setCategory`。

### 7.4 放映厅场景 CinemaScene（`three/CinemaScene.ts`）

- 巨幕：一个高分段平面 + 自定义 `ShaderMaterial`（`SCREEN_FRAG`）：
  - 曲面弯曲：按屏幕 UV 沿水平方向做圆柱式弯曲与透视校正（`uCurve` 控制曲率，0 为平面）；
  - 边缘：圆角遮罩、霓虹描边、外侧泛光；
  - 纹理：`VideoTexture` 实时上传 `<video>` 帧；
  - **色彩线性化**：`videoTexture.colorSpace = THREE.NoColorSpace`，在片元着色器里 `pow(tex.rgb, vec3(2.2))` 手动转线性，避免 VideoTexture 被二次 sRGB 编码导致的画面发白（Washout）。
- 影院环境：背景暗场渐变、两侧荧光幕布/光墙、从上方射向屏幕的投影光束（`AdditiveBlending`）、漂浮尘埃粒子、地面网格倒影；Bloom 强度/半径/阈值按探索与放映厅分别调校。
- 视频播放：`HTMLVideoElement`（`crossOrigin = "anonymous"`，`playsInline`），音源走本地 `/api/media` 代理；`play()` 处理浏览器自动播放策略；`timeupdate / ended / error / waiting` 事件驱动进度上报、自动连播、错误提示；`seekBy / setVolume / toggleMute / setCurve` 与快捷键一一对应。
- 弹幕：`DanmakuController` 将热门评论按固定泳道轮流投放；统一基础滚动速度 `w * (0.116 + rand * 0.004)` 防追尾并乘以 `speed` 倍率；字号 `(17 + rand * 3.2) * clamp(w / 1120, 0.8, 1.14) * scale`；密度映射投放间隔（稀疏 `0.68` / 标准 `0.44` / 密集 `0.26` 秒基准）与同屏上限（16 / 28 / 40）；显示区域 `full` 为 9 条泳道、`half` 为上半屏 5 条泳道；不透明度通过弹幕层 CSS 变量 `--dm-opacity` 即时生效；DOM 元素绝对定位在舞台叠加层中，由 rAF 推进 `translateX`。`configure(settings)` 在字号/速度/密度/区域变化时清空旧弹幕并按新配置重新投放。

### 7.5 叠加层与独立外壳

- `ui/overlay.ts`：探索模式左上角分区徽标、提示条、底部信息卡（序号、标题、UP、数据、进「进入 3D 放映厅」、「换一批」、左右箭头、分页点）；放映厅右上角返回、收藏、沉浸按钮，左上角标题与可点击清晰度下拉菜单（自动 + 当前稿件 `accept_quality` 映射出的 1080/720/480/360，标注「当前实际」），底部玻璃控制条（播放/时间/进度/音量/曲屏/弹幕开关/弹幕设置齿轮），以及底部弹出的弹幕设置面板（开关、不透明度、字号、速度、密度、显示区域）。点击菜单/面板外部或按 `Esc` 关闭；当 `rcmd_reason` 与分区名相同时不重复显示标签。
- `ui/shell.ts`：独立网页版专用 DOM 外壳（侧栏导航 + 顶栏搜索/刷新/沉浸 + 播放条 + 搜索/收藏/历史/设置面板），与 CPUI 原生壳的页面结构一一对应；侧栏分区树在启动时由 `loadCategories()` 拉取 `GET /api/categories` 后动态渲染（`setCategories()`），主分区行 = 选中按钮 + 独立展开/收起 chevron，展开后的二级分区缩进渲染在 `.sh-subs` 中；`syncSidebar()` 只同步高亮与展开状态、不重建 DOM，`updateChrome()` 会自动展开当前分类所在分组。读取失败时退回 `types.ts` 的内置 23 项兜底分组。`StageApp` 在独立模式下把阶段事件（播放状态、收藏变化、历史刷新、toast）同步给它。
- `styles.css`：约 2500 行，深色星空玻璃拟态设计系统，CSS 变量 `--pink #FB7299`、`--cyan #22D3EE`、`--violet #A855F7`；新增 `.sh-zone*` / `.sh-subs` / `.sh-sub*` 分区树样式；响应式适配窄屏。

---

## 8. CPUI 原生壳（`src/ui.rs`、`src/app.rs`）

- 布局：左侧 232 逻辑像素侧栏（品牌手绘 Logo + 探索 + 内容分区 · 全部主分区 + 内容库 + 底部在线状态卡），顶部 64 顶栏（标题/副标题/搜索框/状态/刷新/沉浸），中间舞台占位页或原生页面，底部 86 播放条（封面、标题、UP、清晰度、上一首/播放暂停/下一首、进度条、时间、收藏、浏览器打开、沉浸、状态文案）。
- 分区树：`ui.rs` 遍历 `CATEGORIES` 的 23 个主入口；带 `subs` 的主分区渲染为「主按钮 + 展开/收起徽标」，点击主按钮选中并展开（再次点击已选中且展开的主分区则收起），展开后在 `pl(12)` 缩进列里渲染 `sub-<tid>` 二级分区；`app.rs::zone_expanded` 记录当前展开组，`select_category` 与舞台回传的 `stage_route` 会自动展开所属组；`BILISTAGE_START_CATEGORY` 深链启动时生效。图标由 `category_icon(icon)` 按 icon 键映射到 CPUI 图标。
- 手绘资源：品牌 Logo、视频封面占位、星空电视主视觉用 cpui Canvas 指令绘制；真实封面通过 `backend.image_bytes` 走内存缓存加载成贴图。
- 页面：
  - **探索 / 放映厅**：中间是「舞台占位页」（当 WebView2 舞台未连接或启动中时显示提示 + 重试 / 浏览器打开按钮）；舞台在线时 WebView2 子窗口正好覆盖这一块。
  - **搜索**：关键词、分页、总数、结果卡片列表、空态/加载态；支持「3D 播放」。
  - **收藏 / 历史**：卡片列表、进度条、继续播放、单项删除、两步确认清空；历史最多 60 条。
  - **设置**：SESSDATA 输入/保存/清除（只显示尾号）、3D 舞台（渲染画质分段 极致/均衡/省电、自动环绕星轨开关、重载 3D 舞台、在浏览器打开 3D 网页版）、播放与弹幕（视频清晰度 自动/1080P/720P/480P/360P、弹幕开关、不透明度、字号、速度、密度、显示区域，均为 CPUI 分段/开关控件，变更后经 `POST /api/settings` 持久化并由 `settings` 消息即时同步到舞台）、关于（版本 v1.2.0、数据目录）。
- 舞台消息处理（`app.rs::handle_stage_event`）：
  - `stage_ready`：标记在线，推送设置与当前路由/视频；
  - `stage_route`：舞台用户点了「进入 3D 放映厅 / 返回星轨画廊」，CPUI 同步路由、标题、队列；
  - `playback`：更新 `now_playing`（播放中、时间、时长、清晰度、错误、结束）；若 `bvid` 变化（自动连播）同步视频卡片并在队列中定位新索引；
  - `favorite_changed`：同步收藏状态（舞台自己负责持久化）；
  - `request_immersive`：切换沉浸布局；
  - `toast` / `open_video_failed`：显示提示，失败时按需切换队列。
- `handle_playback` 只在 `auto_advance=true` 时才同步队列索引的旧逻辑已增强：**只要回传的 `bvid` 与当前不同，就从队列里定位新索引并替换视频卡片**，因此舞台自动连播后 CPUI 的上/下一首始终正确。

---

## 9. 状态与同步语义

| 数据 | 写入方 | 存储 | 消费者 |
| --- | --- | --- | --- |
| 收藏 | CPUI 收藏按钮 / 舞台 ♥ / 网页版面板 | `POST /api/favorites` → `state.json` | CPUI 侧栏计数与收藏页、舞台 ♥ 状态、独立网页版面板 |
| 观看历史与进度 | 舞台播放时周期上报 + 暂停/切换/结束时的 `progress` | `POST /api/progress` → `state.json` | CPUI 历史页、网页版历史面板 |
| 设置（SESSDATA / 舞台渲染画质 / 自动旋转 / 视频清晰度 / 弹幕开关、不透明度、字号、速度、密度、显示区域 / 音量） | CPUI 设置页 / 网页版设置面板 / 放映厅清晰度菜单与弹幕设置面板 / 舞台音量滑块 | `POST /api/settings` → `state.json` | 启动时回灌 CPUI 与舞台（`settings` 消息；`video_quality` 变化且舞台在放映厅时按当前进度重载视频） |
| 舞台在线状态 | `/ws` 连接数边界 | 内存 | CPUI 顶栏/侧栏状态、沉浸按钮显隐 |

- **谁持久化什么**：舞台侧的收藏切换由舞台自己 `POST /api/favorites` 后发 `favorite_changed`，CPUI 只同步 UI；CPUI 侧点 ♥ 则由 CPUI 写后端并发 `command set_favorite` 给舞台。
- **历史去重与上限**：`store.rs` 按 `bvid` 合并更新进度与时间，按最近观看排序，超过 60 条裁剪。
- **设置回灌**：`apply_snapshot` 会用 `/api/state` 的 `settings` 覆盖 CPUI 本地偏好并 `sync_settings_to_stage`，所以前端/网页版改设置必须走后端 `patchSettings`，否则会被下一次快照覆盖。

---

## 10. 构建与资源内嵌

- `build.rs`：
  - 递归扫描 `web/dist`，生成 `OUT_DIR/embedded_assets.rs` 中的 `EMBEDDED_ASSETS: &[(&str, mime, &[u8])]`（`include_bytes!` 绝对路径）；
  - 使用 `winresource` 把 `assets/icon.ico` 编进 Windows 资源，写入 ProductName / FileDescription / CompanyName / LegalCopyright；
  - `cargo:rerun-if-changed=web/dist`、`assets/icon.ico`、`build.rs`。
- `web/vite.config.ts`：`base: "./"`（方便 `?standalone=1` 与相对资源路径），dev 代理 `/api`、`/ws` 到 `BILISTAGE_BACKEND`（默认 `http://127.0.0.1:17860`），`ws: true`。
- `scripts/build.ps1`：`npm ci`（如缺依赖）→ `npm run build` → `cargo test --lib` → `cargo build --release` → 组装 `dist/BiliStage` → `Compress-Archive` 生成 zip；全程把 `TEMP/TMP`、npm 缓存与 `CARGO_TARGET_DIR` 指向项目内。
- `scripts/dev.ps1`：`cargo build` → 后台 `bili-stage.exe --web --port 17860` → 等待健康检查 → 前台 `npm run dev`（HMR，浏览器打开 `127.0.0.1:5173/?standalone=1`）。
- 发布版 exe 通过 `#![windows_subsystem = "windows"]` 隐藏控制台窗口；debug 构建保留控制台便于看日志。

---

## 11. 测试与验证方式

- **Rust 单元测试**（`cargo test --lib`，30 项）：协议分区唯一性/覆盖度（23 个主入口 + 128 个二级分区、主分区与 `sub-<tid>` 双向可解析）、SESSDATA 脱敏、清晰度预设与 qn 双向映射、旧版 state.json 新设置字段默认值、WBI 参数编码（保留 `-._~`、中文 URL 编码、参数排序）、北京时间日期换算与 `newlist_rank` 卡片解析、父分区卡片按 `tname` 过滤（含改名别名）、PGC ep_id 解析与试看/备用源/DASH 按期望清晰度回退、URL 白名单/规范化、`util` 格式化与 HTML 清理、`store` 持久化/历史裁剪/设置归一化与钳制、`Hub` 连接边界与广播等。
- **前端类型检查**：`npm run build` 内含 `tsc --noEmit`（由 `package.json` 的 build 脚本执行）与 Vite 产物压缩。
- **实机联调**：
  - WebView2 通过 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9229` 暴露 CDP，可读取 `window.__BILISTAGE__` 状态、截图、验证 GPU 渲染器、播放时间推进与错误为空；
  - CPUI 窗口通过 `PrintWindow(hwnd, hdc, PW_RENDERFULLCONTENT)` 在 150% DPI 下捕获完整原生界面（WebView2 子窗口不在其中，属捕获 API 限制）；
  - 独立网页版用无头 Edge（`--headless=new --remote-debugging-port=9333`）验证 GPU WebGL 渲染、面板交互与搜索；
  - release 单文件版用 `--web --port 17861` 验证内嵌前端与热门/搜索接口。
- `shots/` 内截图即上述验证的真实产物。`00-overview-*.jpg` 是原生壳截图与对应 1722×1065 舞台截图的拼合预览（原因见 README 说明）。

---

## 12. 已知取舍

1. **WebView2 依赖**：Win11 自带；缺失时可退回浏览器独立网页版。
2. **CPUI 与 WebView2 是两个窗口**：缩放、拖动由 `stage-host` 每 16ms 轮询对齐；极少数情况下拖动窗口边缘可能看到 1 帧延迟，属于双窗口方案的固有代价。
3. **playurl 以 html5 单文件为主**：换取零额外解密/合流依赖与稳定 720P；客户端只做备份与降级：UGC 走 `/x/player/playurl`，PGC 自动回退 `/pgc/player/web/playurl`，DASH 仅作为没有 `durl` 时的无声兜底，不引入 1080P+ 分离流合流。
4. **弹幕来自热门评论**：没有接入实时弹幕流（需要 protobuf/gRPC 与更复杂的协议），用热门评论模拟漂浮弹幕，观感与离线可复现性更好。
5. **媒体代理不做磁盘缓存**：视频走 Range 透传，不在本地落盘，避免版权与大体积缓存问题；图片为内存 LRU/Map 缓存，重启即清。