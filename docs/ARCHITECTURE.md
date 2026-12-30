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
| B 站客户端 | `src/bili.rs` | reqwest 客户端（rustls）+ 独立媒体客户端 `media_http`、匿名指纹（`buvid3/buvid4`）、WBI 签名、Cookie（`SESSDATA`）、热门/排行/分区近期热门 `newlist_rank`/分区投稿 `newlist`/二级分区降级链 `zone_feed`/搜索/详情/playurl（UGC + PGC 回退、备用 CDN、试看标注、完整清晰度目录探测）/`download_plan` 下载取流与 `playback_plan` 合流播放取流（共用 `plan_impl`，单文件或 DASH 音视频）/相关推荐/评论/标签/账号 |
| 下载管理器 | `src/download.rs` | `DownloadManager`：任务队列持久化 `downloads.json`、创建/取消/重试/移除/打开位置、Range 续传、备用 CDN 回退、单文件直下与 DASH 音视频 ffmpeg 合流（失败回退音频 AAC）、ffmpeg 探测、进度节流广播 |
| 实时混流与合流缓存（v1.5） | `src/merge.rs` | `MergeManager`（挂在 `Backend.merge`）：为仅 DASH 提供的高清档位启动 ffmpeg 边下边混任务（`-c copy -movflags frag_keyframe+empty_moov+default_base_moof -f mp4 pipe:1`），把 fMP4 块追加写入 `<data_dir>/merge/<id>.live.part` 并通过 `live_stream` 尾随读取输出给 MSE；读完后 remux 为 faststart `<id>.mp4` 缓存；`mse_mime_for` 生成 MSE MIME、`live_path`/`final_path`、进度查询、按 2 GiB 上限（`BILISTAGE_MERGE_CACHE_MB`）按 mtime 淘汰最旧缓存、启动清理 `*.part`、成功后延迟 45s 删除 `.live.part` |
| 后端聚合 | `src/backend.rs` | 持有 `BiliClient`、`StateStore`、`DownloadManager`、`MergeManager`、feed 缓存（TTL 180 秒，空结果不缓存，网络失败退回旧缓存）、图片内存缓存、`Hub` 客户端集合、`UiEvent` 通道（通知 CPUI，含 `Downloads`）；`playback()` 决定单文件代理、实时混流或合流缓存播放，`wrap_stream_input()` 把 DASH 单路流包装成 `/api/media` 代理 URL 供 ffmpeg 读取，`mark_merge_capability()` 合并 ffmpeg 可用性与清晰度目录状态 |
| HTTP/WS 服务 | `src/server.rs` | axum 路由：REST API（含 `/api/play` 的 `merge=1` 与 `qualities` 目录、`/api/live/{name}` 实时 fMP4 流、`/api/merge/{id}`、`/api/merged/{name}` 本地 Range 流、`/api/downloads*`）、`/ws`、`/api/img`、`/api/media`、静态前端（debug 磁盘优先 / release 内嵌优先）、CORS |
| 持久化 | `src/store.rs` | `state.json` 原子写入（写 `.tmp` 再 rename），收藏、历史（最多 60 条）、设置（含 `video_quality` 扩展档位、`download_dir` 与 v1.6 `stage_glow`） |
| 共享模型 | `src/protocol.rs` | `VideoCard`、`FeedResponse`、`PlayInfo` / `QualityOption`、`DownloadJob` / `DownloadsResponse`、`Settings`、`StateSnapshot` 等 REST/WS 数据结构，质量偏好/清晰度标签辅助函数，全量内容分区表 `CATEGORIES`（23 个主入口 + 128 个二级分区，`SubZone` / `CategoryInfo`）、`category_info()` 与 `category_groups()`（供 `/api/categories`） |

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

- **CPUI → 后端**：所有耗时操作通过 `Backend` 的 async 方法执行，结果经 `UiEvent` 通道回到界面线程（`Feed` / `Search` / `Video` / `Account` / `Snapshot` / `Downloads` 等），界面不阻塞。
- **CPUI → 舞台**：`hub.send(Value)` 向所有已连接的 WebSocket 客户端广播（正常只有舞台子进程；独立网页版的事件连接/调试客户端也会收到，包括 `settings` / `layout` / `fullscreen` / `downloads`）。
- **舞台 → CPUI**：`/ws` 收到舞台文本帧后 `notify_ui(UiEvent::Stage(v))`；连接数从 0→1 时通知 `StageConnected`，1→0 时通知 `StageDisconnected`。
- **下载**：下载任务由 `tokio::spawn` 的后台协程推进，状态变化时调用 `Backend::push_downloads` → WS 广播 `{type:"downloads"}` + `UiEvent::Downloads(DownloadsResponse)`，CPUI 与独立网页版都能实时刷新进度。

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
  - 沉浸模式 / 真全屏：`0,0,0,0`（舞台窗口覆盖整个客户区；真全屏时 CPUI 主窗口本身也切为无边框全屏，舞台随之铺满整屏）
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
| 播放地址 | `/x/player/playurl?bvid=&cid=&qn=<qn>&fnval=16&fnver=0&fourk=1&otype=json&platform=html5&high_quality=1` | 匿名返回单文件 MP4（`durl[0]`），最多 3 段；同时收集 `backup_url` 备用 CDN；失败/为空时去掉 `fnval` 重试 360P 单文件，仍只有 DASH 时退回单条 AVC 视频流（标注 ` · 无声`）；`qn` 来自 `quality` 偏好，支持 `auto/360/480/720/1080` 以外的扩展档位（`qn112/116/120/125/126/127`、`HDR`、`DV`、`4K`、`8K`、`1080P60`、`1080P+` 等） |
| 清晰度目录探测 | `/x/player/playurl?bvid=&cid=&qn=127&fnval=4048&fnver=0&fourk=1&otype=json`（PGC 回退 `/pgc/player/web/playurl?ep_id=&cid=&qn=127&fnval=4048…`） | v1.3：`/api/play` 额外带当前 Cookie 探测一次，读取 `accept_quality / accept_description / support_formats / dash.video / dash.audio`，交给 `build_quality_catalog` 生成完整 `QualityOption[]`（含 8K / 杜比视界 / HDR / 4K / 1080P60 / 1080P+ / 1080P / 720P / 480P / 360P 及徽标、可播/可下/需合流/需登录/需大会员说明）；探测失败不影响播放，至少保留当前实际档位 |
| 下载取流 | `download_plan` / `playback_plan`（复用上述 UGC / PGC 解析逻辑） | 按 `quality`/`qn` 选流：`auto` 取当前账号可得最高档，显式档位按距离选择；durl 单文件直下；仅 DASH（或有 ffmpeg 且目标档位只在 DASH 中提供）时分别选视频流（目标档位优先原档、缺失时降级到不高于目标的最高 AVC 档，仅在无 AVC 时选 HEVC/AV1）与音频流（AAC 优先，其次杜比/无损音轨）。`playback_plan`（v1.4）供 `/api/play?merge=1` 使用：只请求一次 playurl + 探测，同时给出 `PlayInfo` 与 `DownloadPlan`，并附带每个清晰度档位的 `merge_playable`（DASH 音视频齐备且非试看越权） |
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
- **`/ws`**：使用 `WebSocketUpgrade`；注册到 `Hub` 后启动发送任务（`mpsc::UnboundedReceiver<String>` → WS 文本帧），接收到的合法 JSON 文本帧转成 `UiEvent::Stage` 发给 CPUI；断开时注销并只在最后一个客户端离开时通知 `StageDisconnected`。Hub 同时广播下载进度消息 `{type:"downloads", items, dir, ffmpeg, active}`（独立网页版事件连接只监听它）。
- **视频下载（v1.3，`src/download.rs`）**：
  - `DownloadManager` 绑定 `data_dir` 与 `downloads.json`：启动加载时把遗留的 queued/resolving/downloading/merging 任务标为 `error`（提示被中断，可重试）；任务 ID 形如 `dl-<时间戳>-<序号>`。相同 bvid/cid/清晰度且进行中的任务会被复用。
  - `download_plan` 决定下载方式：单文件 durl 直接流式写 `<成片名>.part`，完成后改名；DASH 分别下载视频流 `.video.part` 与音频流 `.audio.part`（Range 续传，取消/失败重试会从剩余字节继续），再调用本机 `ffmpeg.exe` 合流：先 `-c copy -movflags +faststart` 无损封装，失败回退 `-c:v copy -c:a aac`；成功后清理临时文件。ffmpeg 在 `BILISTAGE_FFMPEG`、exe 同级与祖先目录中探测；未找到时 `needs_merge` 档位不可下载。
  - 任务创建时记录 `dir`（当前下载目录，默认 `<data_dir>/downloads`，设置 `download_dir` 可改）：后台下载写入该目录；重试时刷新为最新设置。成片名 `{清理后的标题}-{bvid}-{qn短名}.mp4`，重名追加序号。完成后按最终磁盘文件大小回填 `downloaded/total`。
  - 进度节流：下载循环约每 300ms 以及每次状态切换时调用 `Backend::push_downloads`，经 WS 广播并把 `DownloadsResponse` 发给 CPUI（`UiEvent::Downloads`）。`/api/downloads` 支持 `GET` 与 `POST`（创建）；`/cancel`、`/retry`、`/remove`（可带 `delete_file`，仅允许删除任务记录目录/当前目录/默认目录内的文件）、`/reveal`（在资源管理器中打开目录或定位成片）。
- **实时混流与合流缓存（v1.5，`src/merge.rs` + `Backend::playback` + `src/server.rs`）**：
  - `/api/play?...&merge=1`：`Backend::playback(bvid, cid, qn, auto, merge)` 先解析 cid。`merge=true` 且检测到 ffmpeg 时调用 `BiliClient::playback_plan` 得到 `PlayInfo + DownloadPlan`（单次 playurl + 单次 `fnval=4048` 探测）；否则走原 `playurl` 旧链路。`mark_merge_capability(&mut info, merge)` 把 `merge_playable` 档位与 ffmpeg 可用性合并：可合流时 `playable=true`、`note="实时混流播放（边下边混，首次自动缓存）"`；未带 `merge=1` 时 `note="需合流播放（/api/play?merge=1）"`；无 ffmpeg 时保持不可播并提示安装 ffmpeg（仍可下载）。`auto` 语义：匿名在单文件与 DASH 中优先单文件（720P）；已登录 `auto` 取 `qn` 更高者（可能直接实时混流最高档）；显式档位按与目标档位的距离选择。
  - 计划为 `DownloadKind::Dash { video, audio }` 时：先生成缓存键 `merge_cache_key`（`<bvid>-<cid>-<qn>-<md5(codecs/size/bandwidth/audio/duration) 前 10 位>`，仅安全字符），调用 `MergeManager::get_or_start_live(backend, id, quality, quality_label, total_hint, video, audio)`。成片 `<id>.mp4` 已存在直接返回 `done`；进行中（`preparing` / `streaming` / `downloading` / `merging`）复用同一任务；否则创建 `<id>.live.part`、插入 `preparing` 状态并 `tokio::spawn` 后台实时混流任务。`done` 时返回 `urls=[{base}/api/merged/{id}.mp4]`、`segments=[duration]`、`size=成片字节`、`merged=true`、`merge=None`、`live=None`。任务未完成时返回 `quality / quality_label / hdr / dolby_vision / duration / size(估算)` 与 `urls=[]`、`merged=false`、`merge=Some(MergeProgress)`；`mse_mime_for(&video.codecs, &audio.codecs)` 非空时再附带 `live=Some(LiveStreamInfo { id, url: "{base}/api/live/{id}.mp4", mime, duration, quality, quality_label })`。`total_hint` 传 `est_size`（视频流+音频流大小之和，缺失时取 `info.size`）供进度估算。DASH 单路流通过 `wrap_stream_input()` 包装成 `/api/media?u=<首地址>&bv=&seg=0&qn=&cid=&b=<备用CDN以|拼接>` 单 URL 供 ffmpeg 读取（代理具备备用 CDN 回退与直链过期重解析）。单文件计划与旧链路完全一致（`/api/media` 包装，包含 `bvid/cid/seg/qn/b` 参数）。
  - 后台任务 `run_live_job` → `run_live_inner`：用 tokio `Command` 启动 ffmpeg：`-hide_banner -loglevel error -nostdin -y -i <video_proxy_url> -i <audio_proxy_url> -map 0:v:0 -map 1:a:0 -c copy -movflags frag_keyframe+empty_moov+default_base_moof -f mp4 pipe:1`；stdout 以 64KB 块追加写入 `<id>.live.part`，stderr 异步收集末尾 2400 字符用于报错。每 150ms 更新进度（`status=streaming`、`phase="实时混流传输中…"`、`progress = written / est * 0.94` 限制在 0.01–0.94、`speed` 为每秒新增字节）。ffmpeg 退出成功后置 `merging`，`spawn_blocking(finalize_fmp4)` 用 `-c copy -movflags +faststart -f mp4` 把 `live.part` 封装为 `<id>.final.part` 再 rename 为 `<id>.mp4`；`done` 后 `downloaded/total` 回填成片大小并调用 `prune_cache` 淘汰最旧成片，成功 45 秒后再删除 `<id>.live.part`。失败则立即删 `live.part` 并置 `error`。启动时 `cleanup_parts` 清理遗留 `*.part`（含 `*.live.part`）。
  - `GET /api/live/{name}`：`api_live` 解析 `<id>.mp4` 并映射到 `MergeManager::live_path(id)`；不存在返回 404「实时混流缓冲不存在或已转为本地缓存」。打开 `live.part` 后以 `Body::from_stream(crate::merge::live_stream(...))` 输出：`live_stream` 用 `stream::unfold` 持同一个 `tokio::fs::File` 句柄，读到 EOF 且任务状态仍为 `preparing` / `streaming` / `downloading` 时每 30ms 轮询继续读（尾随增长文件），状态为 `merging` / `done` / 未知则结束流，任务 `error` 时返回 `io::Error`。响应头 `Content-Type: video/mp4`、`Accept-Ranges: none`、`Cache-Control: no-store`，chunked 无 `Content-Length`。
  - `GET /api/merge/{id}`：`api_merge_status` 返回 `MergeProgress`（非法/未知 id 404）；前端仅在 MSE 不可用而等待封装时约每 600ms 轮询。
  - `GET /api/merged/{name}`：`api_merged` 校验 `<id>.mp4` 并映射到 `MergeManager::final_path`；`parse_http_range` 解析单段 `Range`（`start-end` / `start-` / 越界截断），用 `tokio::fs::File` + `seek` + `take` + `ReaderStream` 流式返回 206（`Content-Range / Content-Length / Accept-Ranges: bytes`），不合法返回 416，无 Range 返回 200；`Cache-Control: no-store`。
  - 前端回退：① `fetchPlayableInfo` 抛错（合流计划解析失败/任务 error/轮询连续失败）→ toast 后以 `quality:"auto", merge:false` 重进放映厅；② `onCinemaError` 在实时混流 / 合流成片解码失败、或实时流中断时（`lastPlayInfo.merged || lastPlayInfo.live` 且当前未禁用合流）→ toast 后以 `quality:"auto", merge:false` 回退到单文件链路并保持当前进度；`mergeDisabledForOpen` 防止循环回退，不修改用户保存的清晰度偏好。③ v1.6.1 起 `buildQualityMenu` 在 `downloads.ffmpeg` 就绪且 `quality.merge_playable` 为真时，即使当前 `PlayInfo` 是 `merge=0` 回退链路下发的（`playable=false`）也把档位显示为可点击的「实时混流」，不再误标「仅下载可用（需 ffmpeg 合流播放）」；`changeVideoQuality` 仅在「保存偏好」与「当前实际生效偏好 `currentQualityPref`」都等于所选档位时才跳过，回退到 `auto` 后再次点击原高档位会重新以 `merge=1` 尝试。
- **静态资源**：`disk_dist_dir()` 先看 `BILISTAGE_WEB_DIST`，再看 `CARGO_MANIFEST_DIR/web/dist`；**debug 构建**优先磁盘（改前端刷新即生效），**release 构建**默认只用 `build.rs` 内嵌的 `EMBEDDED_ASSETS`；找不到具体文件时回退 `index.html`（SPA），并设置 `immutable` 长缓存（`assets/`）或 `no-cache`。
- **白名单域名**：`hdslb.com`、`bilibili.com`、`bilivideo.com`、`bilivideo.cn`、`biliapi.net`、`biliapi.com`、`akamaized.net`、`szbdyd.com`、`biliimg.com` 及其子域，仅 `http/https`。

---

## 7. 前端 3D 舞台（`web/src`）

### 7.1 StageApp 总控（`app.ts`）

- 依据 URL 参数判定模式：`?embed=1` 为舞台嵌入模式（显示舞台 + 叠加层，经 `/ws` 与 CPUI 通信，隐藏 `sh-*` 外壳）；`?standalone=1` 为独立网页版（显示 `StandaloneShell` 导航/顶栏/播放条/面板，数据走 REST，另建一条轻量 WS 只接收 `downloads` 广播）。
- 持有：`StageEngine`、`ExploreScene`、`CinemaScene`、`ExploreOverlay`（DOM 叠加）、`CinemaOverlay`、`DanmakuController`、`StandaloneShell`（仅独立版）；v1.3 增加 `downloads` 状态、下载轮询兜底定时器与事件 WS。
- 数据流：启动时 `loadCategories()` → `GET /api/categories` → `shell.setCategories()` 渲染侧栏分区树；`loadFeed(category, refresh)` → `GET /api/feed`（`category` 可为 `popular`、`all`、主分区 id 或 `sub-<tid>`）；`selectCard` → `explore.highlight`；`openCard` → `enterCinema`（`/api/video` 取详情 → `fetchPlayableInfo` 调 `/api/play?...&merge=1`、`qualities` 清晰度目录 → `CinemaScene.play`，同时把完整档位与下载数据交给叠加层）；评论 → `/api/comments` → 解析并送入 `DanmakuController`。
- 实时混流 / 合流流：`enterCinema` 默认 `merge=true`（`mergeDisabledForOpen` 为真时 `merge=false`）；`fetchPlayableInfo` 首轮 `api.play(bvid, cid, quality, true)`：
  - 若返回 `PlayInfo.live` 且 `isLiveMseSupported(live.mime)`：立即把 `live` 交给 `CinemaScene.play`，顶部追加「实时混流」徽标，加载遮罩显示「正在实时混流… / DASH 音视频边下边混 · 正在预热曲面巨幕」（不再轮询等待封装）；
  - 若返回 `PlayInfo.merged=true`：直接走 `/api/merged/<id>.mp4` 缓存，顶部「合流」徽标；
  - 否则（MSE 不支持该编码，或旧链路无 `live`）进入等待循环（最多 8 轮）：给顶部标签追加「合流」徽标、用 `applyMergeProgress` 把加载遮罩切换为「正在合流 {label}」并驱动细进度条（准备 2% / 实时传输或下载阶段显示 `phase pct% · 已下/总量 · 速度 · 首次合流后自动缓存` / 封装中 96%），再经 `waitForMerge` 约每 600ms 轮询 `/api/merge/{id}`（连续 5 次失败报错），完成后重新请求 `/api/play?merge=1` 拿到 `/api/merged/<id>.mp4`。失败回退见第 6 节。
- MSE 实时混流播放器（`web/src/mse.ts`，v1.6.1 加固）：`isLiveMseSupported(mime)` 封装 `MediaSource.isTypeSupported`；`MseLivePlayer.start(url, mime, duration, callbacks)` 创建 `MediaSource` + objectURL 赋给 `<video>`，`sourceopen` 时设置 `ms.duration = duration` 并 `addSourceBuffer(mime)`，同时监听 `<video>` 的 `timeupdate / seeking / seeked / play / playing / progress` 重新驱动 `pump()`。`fetch(url)` 用 `ReadableStream` reader 逐块读入队列，**队列 ≥16 块或 ≥8 MiB 时暂停读取（HTTP 背压，后端 `live_stream` 随文件增长继续提供，数据不会丢）**。`pump()` 每次只 append 一块（`updateend` 续泵，`sb.updating` 时等待）：① 估算缓冲 `bufferedBytes` 超过软水位 64 MiB 时 `evictBefore(currentTime - 12s)` 回收旧缓冲（`sb.remove`，按时间占比扣减估算字节）；② 前方缓冲 `bufferedEnd - currentTime > 30s`，或再加一块将超过硬上限 96 MiB 且前方仍有 >2s 时，暂停追加，等播放推进后由 `timeupdate` 恢复；③ `QuotaExceededError` 时先 `shrinkBudget()` 下调水位（前方秒数×0.6、硬上限收缩到当前占用的 65%），再尝试回收 `currentTime - 1s` 之前的数据并重试；实在无数据可回收（如刚起播自动播放被拦）则置 `quotaBlocked`，等播放推进后的 `timeupdate` 再次驱动回收/重试；④ 网络结束且队列排空后 `ms.endOfStream()`；⑤ `stop()` 中止 fetch、解绑播放事件、清队列与状态并 revoke objectURL；`onError` 上抛供 `CinemaScene` 触发单文件回退。
- 下载流：`startCurrentDownload()` → `POST /api/downloads`（自动或所选档位）→ 之后由事件 WS 的 `downloads` 广播驱动 `applyDownloads()` 刷新下载弹层/下载管理页，`ensureDownloadPolling()` 在广播缺失时以约 900ms 间隔轮询 `/api/downloads` 兜底；`handleDownloadAction()` 封装取消/重试/打开位置/移除/删除文件，`refreshDownloads()` 在进入下载页与每次操作后调用。
- 真全屏：`toggleFullscreen()` 在嵌入模式下向 CPUI 发 `{type:"request_fullscreen", value}`；独立网页版调用 `document.documentElement.requestFullscreen()` / `exitFullscreen()`，并监听 `fullscreenchange` 同步 `html.fs-shell` 与按钮状态；`Esc` 顺序为关闭菜单/弹层 → 退出全屏 → 退出沉浸 → 返回探索。
- 轮询/事件：读取 `state` 初始化收藏与历史；播放时定时上报 `/api/progress`（并回传 `playback` 消息给 CPUI）；`favorite` 切换先更新本地与舞台，再 `POST /api/favorites`。
- 快捷键见 README（`F` 真全屏、`I` 沉浸、`C` 曲面/平面、`D` 弹幕、`M` 静音、`F11` 由 CPUI 处理）；在输入框或面板打开时让位给输入/关闭面板。

### 7.2 渲染引擎（`three/engine.ts`）

- `WebGLRenderer`（antialias，`powerPreference: high-performance`），`ACESFilmicToneMapping`，`toneMappingExposure` 随场景调整。
- `EffectComposer`：`RenderPass` → `UnrealBloomPass` → `OutputPass`；画质档位控制是否启用 Bloom 与粒子密度；v1.6 新增独立的「舞台炫光」开关 `StageEngine.setGlow(enabled)`（不改变 `quality / pixelScale`，仅重新调用当前场景的 `setQuality(quality, quality !== "low", particleScale, glow)`）：关闭时 `bloomPass.enabled = bloomEnabled && glowEnabled = false`，并隐藏场景的 `haloMesh`（探索页小电视背光晕 / 放映厅银幕背后大光晕）；开启时按原画质档位恢复。探索场景、放映场景与引擎切换 `setActive` 时均传入 `glow`。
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
- 影院环境：背景暗场渐变、两侧荧光幕布/光墙、从上方射向屏幕的投影光束（`AdditiveBlending`）、漂浮尘埃粒子、地面网格倒影；Bloom 强度/半径/阈值按探索与放映厅分别调校。**v1.6.2 播放区保护**：屏幕 `renderOrder = 20` 在透明队列中最后绘制，任何加法混合特效（微尘、投影光束等）都不能叠到视频画面上；浮尘 `layoutDust(aspect)` 用参考相机把全部粒子排在当前画幅下曲面银幕 NDC 投影包围盒之外的左 / 右 / 上 / 下四条安全边带（`resize` 且宽高比变化时重排，深度 z ∈ [-4.5, 6.0] 保留远近层次）；`updateScreenMask()` 每帧按当前相机、曲率投影银幕上下边缘 18 个采样点得到含 0.02 安全边距的 NDC 包围盒 `uScreenRect`，`DUST_FRAG` 用 `gl_FragCoord / uResolution` 换算 NDC 后对落入其中的像素直接 `discard`——即便粒子漂移或相机视差也不会出现在播放区内；`setQuality` 的绘制数量钳制到 `dustMax`。
- 视频播放：`HTMLVideoElement`（`crossOrigin = "anonymous"`，`playsInline`），音源走本地 `/api/media` 代理；`play()` 处理浏览器自动播放策略；`timeupdate / ended / error / waiting` 事件驱动进度上报、自动连播、错误提示；`seekBy / setVolume / toggleMute / setCurve` 与快捷键一一对应。v1.5 增加 `live: MseLivePlayer` 与 `liveActive` 状态：`load()` 先 `stopLive()`，若 `PlayInfo.live` 且 MSE 支持则清空 `segments/segmentDurations`、按续播点设置 `pendingSeek`、`startLive()` 直接播 `/api/live/<id>.mp4`（`autoplay` 时统一 `tryAutoplay()` 处理 `NotAllowedError`）；`stopLive()` 停止 MSE 并在 `src` 为 `blob:` 时暂停 + 卸掉 `src` + `load()`；`fail()` 若 `liveActive` 先停 live 再走错误/回退逻辑，避免 `<video>` error 二次触发；播放条时长由 `MediaSource.duration` 提前给出完整时长，可拖动到未缓冲位置等待数据追上来。
- 弹幕：`DanmakuController` 将热门评论按固定泳道轮流投放；统一基础滚动速度 `w * (0.116 + rand * 0.004)` 防追尾并乘以 `speed` 倍率；字号 `(17 + rand * 3.2) * clamp(w / 1120, 0.8, 1.14) * scale`；密度映射投放间隔（稀疏 `0.68` / 标准 `0.44` / 密集 `0.26` 秒基准）与同屏上限（16 / 28 / 40）；显示区域 `full` 为 9 条泳道、`half` 为上半屏 5 条泳道；不透明度通过弹幕层 CSS 变量 `--dm-opacity` 即时生效；DOM 元素绝对定位在舞台叠加层中，由 rAF 推进 `translateX`。`configure(settings)` 在字号/速度/密度/区域变化时清空旧弹幕并按新配置重新投放。

### 7.5 叠加层与独立外壳

- `ui/overlay.ts`：探索模式左上角分区徽标、提示条、底部信息卡（序号、标题、UP、数据、进「进入 3D 放映厅」、「换一批」、左右箭头、分页点）；放映厅右上角返回、收藏、**下载按钮与下载弹层**、**真全屏按钮**、沉浸按钮，左上角标题与清晰度按钮/下拉菜单（v1.3 使用 `PlayInfo.qualities` 完整目录：每项显示档位名、`tags` 徽标（HDR/杜比视界 琥珀色，4K/8K/60帧/高码率/杜比音效 青色）、`note` 说明、禁用态、「当前实际」标记；v1.4 对可合流档位追加「合流」标签、可点击走合流播放；v1.5 将可合流档位标签改为「实时混流」（无 tags 时自动补上），note 兜底为「点击后实时混流播放（边下边混，首次自动缓存）」，未带 `merge_playable` 的目录保持禁用；无 `qualities` 时回退 `accept_quality`；菜单可滚动），居中加载遮罩 `#cin-loading`（v1.4 增加 `.center-body` 与 `#cin-loading-bar > i#cin-loading-fill`，「合流」加载时由 `setLoading(loading, title, sub, progress)` 第 4 个参数驱动 0–1 细进度条，普通加载不显示进度条；v1.5 实时混流加载文案为「正在实时混流… / DASH 音视频边下边混 · 正在预热曲面巨幕」），底部玻璃控制条（播放/时间/进度/音量/**炫光开关**/曲屏/弹幕开关/弹幕设置齿轮；v1.6 的 `#cin-glow` 按钮由 `setGlow(on)` 同步高亮、太阳图标与「炫光 开 / 关」文案，点击回调 `onToggleGlow`），底部弹出的弹幕设置面板（开关、不透明度、字号、速度、密度、显示区域），以及 `#cin-dl-panel` 下载弹层（自动 + 各清晰度单选、可下/需合流/需登录提示、ffmpeg 未检测警告条、开始下载、打开下载文件夹、当前视频任务卡片：进度条/阶段/速度/取消/重试/打开位置/移除/删除文件、保存目录）。清晰度菜单、弹幕面板、下载弹层三者互斥，点击外部或按 `Esc` 关闭；当 `rcmd_reason` 与分区名相同时不重复显示标签。
- `ui/shell.ts`：独立网页版专用 DOM 外壳（侧栏导航 + 顶栏搜索/刷新/真全屏/沉浸 + 播放条 + 搜索/收藏/历史/**下载管理**/设置面板），与 CPUI 原生壳的页面结构一一对应；侧栏分区树在启动时由 `loadCategories()` 拉取 `GET /api/categories` 后动态渲染（`setCategories()`），主分区行 = 选中按钮 + 独立展开/收起 chevron，展开后的二级分区缩进渲染在 `.sh-subs` 中；`syncSidebar()` 只同步高亮与展开状态、不重建 DOM，`updateChrome()` 会自动展开当前分类所在分组。读取失败时退回 `types.ts` 的内置 23 项兜底分组。侧栏新增「下载管理」入口与进行中数量徽标；`renderDownloads()` 渲染任务卡片（封面、标题、UP、质量徽标、进度、错误、成片文件名、操作按钮），「删除本地文件」为 3.6 秒两步确认；设置页新增「下载与本地文件」卡片（`#sh-dl-dir-input`、保存目录、恢复默认、打开当前目录、ffmpeg 状态）。`StageApp` 在独立模式下把阶段事件（播放状态、收藏变化、历史刷新、下载、全屏、toast）同步给它。
- `styles.css`：深色星空玻璃拟态设计系统，CSS 变量 `--pink #FB7299`、`--cyan #22D3EE`、`--violet #A855F7`；v1.3 追加 `html.fs-shell`（真全屏时隐藏独立外壳侧栏/顶栏/播放条，使舞台占满视口）、`.q-badge` 清晰度徽标、`.dl-panel` / `.dl-q-*` 下载弹层、`.dlm-*` 下载管理页与 `.btn-danger(.confirming)` 两步确认样式；v1.4 追加 `.center-body`、`.cin-loading-bar` / `.cin-loading-fill`（合流进度条）与清晰度菜单「合流」标签样式；响应式适配窄屏。

---

## 8. CPUI 原生壳（`src/ui.rs`、`src/app.rs`）

- 布局：左侧 232 逻辑像素侧栏（品牌手绘 Logo + 探索 + 内容分区 · 全部主分区 + 「下载管理」+ 内容库 + 底部在线状态卡），顶部 64 顶栏（标题/副标题/搜索框/状态/刷新/真全屏/沉浸），中间舞台占位页或原生页面，底部 86 播放条（封面、标题、UP、清晰度、上一首/播放暂停/下一首、进度条、时间、收藏、下载当前视频、真全屏、浏览器打开、沉浸、状态文案）。
- 分区树：`ui.rs` 遍历 `CATEGORIES` 的 23 个主入口；带 `subs` 的主分区渲染为「主按钮 + 展开/收起徽标」，点击主按钮选中并展开（再次点击已选中且展开的主分区则收起），展开后在 `pl(12)` 缩进列里渲染 `sub-<tid>` 二级分区；`app.rs::zone_expanded` 记录当前展开组，`select_category` 与舞台回传的 `stage_route` 会自动展开所属组；`BILISTAGE_START_CATEGORY` 深链启动时生效。图标由 `category_icon(icon)` 按 icon 键映射到 CPUI 图标。
- 手绘资源：品牌 Logo、视频封面占位、星空电视主视觉用 cpui Canvas 指令绘制；真实封面通过 `backend.image_bytes` 走内存缓存加载成贴图。
- 页面：
  - **探索 / 放映厅**：中间是「舞台占位页」（当 WebView2 舞台未连接或启动中时显示提示 + 重试 / 浏览器打开按钮）；舞台在线时 WebView2 子窗口正好覆盖这一块。
  - **搜索**：关键词、分页、总数、结果卡片列表、空态/加载态；支持「3D 播放」。
  - **收藏 / 历史**：卡片列表、进度条、继续播放、单项删除、两步确认清空；历史最多 60 条。
  - **下载管理（v1.3）**：`Route::Downloads`，标题显示任务数 / 进行中数 / ffmpeg 状态，列表展示任务卡片（标题、BV、清晰度与 HDR / 杜比视界 / DASH 合流 / 自动标签、状态与进度条、已下载 / 总字节与速度、错误 / note / 成片文件），支持取消 / 重试 / 打开位置 / 移除记录 / 两步确认删除本地文件；`Msg::Downloads(DownloadsResponse)` 与 `UiEvent::Downloads` 实时刷新。
- **设置**：SESSDATA 输入/保存/清除（只显示尾号）、3D 舞台（渲染画质分段 极致/均衡/省电、**舞台炫光开关**（`pref_stage_glow`，改变生成 `stage_glow` patch）、自动环绕星轨开关、重载 3D 舞台、在浏览器打开 3D 网页版）、播放与弹幕（视频清晰度 自动/1080P/720P/480P/360P、弹幕开关、不透明度、字号、速度、密度、显示区域，均为 CPUI 分段/开关控件，变更后经 `POST /api/settings` 持久化并由 `settings` 消息即时同步到舞台）、**下载与本地文件**（下载目录输入框 + 保存目录 / 恢复默认 / 打开当前目录，显示当前生效目录与 ffmpeg 状态，经 `download_dir` patch 持久化）与关于（版本 v1.6.2、数据目录，关于页含「实时混流」与「舞台炫光」架构说明行）。
- **真全屏（v1.3）**：`BiliApp::set_fullscreen(on)` 只在探索 / 放映厅且舞台在线时生效；`fullscreen` 与 `immersive` 共用 `apply_stage_layout()`（`layout.txt` 写 0 边距并向舞台发 `layout immersive:true`），同时向舞台发 `{type:"fullscreen", on}` 控制画面内「退出全屏」按钮；`pending_fullscreen` 在 `ui()` 每帧消费并调用 `ui.set_fullscreen(on)`。`ui.rs` 处理 `F11` 切换与 `Esc`（先取消删除确认 → 退全屏 → 退沉浸）；全屏时主窗口无边框铺满屏幕，中间区域用占位文案提示按 F11 / Esc 或画面内按钮退出。
- 舞台消息处理（`app.rs::handle_stage_event`）：
  - `stage_ready`：标记在线，推送设置（含 `download_dir`）与当前路由/视频，并在全屏时补发 `fullscreen` + `layout`；
  - `stage_route`：舞台用户点了「进入 3D 放映厅 / 返回星轨画廊」，CPUI 同步路由、标题、队列；
  - `playback`：更新 `now_playing`（播放中、时间、时长、清晰度、错误、结束）；若 `bvid` 变化（自动连播）同步视频卡片并在队列中定位新索引；
  - `favorite_changed`：同步收藏状态（舞台自己负责持久化）；
  - `request_immersive`：切换沉浸布局；
  - `request_fullscreen`：切换真全屏（舞台内按 `F` 或点全屏按钮触发）；
  - `toast` / `open_video_failed`：显示提示，失败时按需切换队列。
- 下载（v1.3）：`after_start` 调 `refresh_downloads()`；`start_download_current()` 用 `now_playing` 的 bvid/title/author/cover 与当前默认清晰度偏好发起 `POST /api/downloads`（`cid=0` 由后端补全）；`cancel_download_id` / `retry_download_id` / `remove_download_id(id, delete_file)` / `reveal_download_id` 通过后台任务调用对应 API 并刷新列表；`stage_disconnected` 时清空 `fullscreen` 并把 layout 复位。
- `handle_playback` 只在 `auto_advance=true` 时才同步队列索引的旧逻辑已增强：**只要回传的 `bvid` 与当前不同，就从队列里定位新索引并替换视频卡片**，因此舞台自动连播后 CPUI 的上/下一首始终正确。

---

## 9. 状态与同步语义

| 数据 | 写入方 | 存储 | 消费者 |
| --- | --- | --- | --- |
| 收藏 | CPUI 收藏按钮 / 舞台 ♥ / 网页版面板 | `POST /api/favorites` → `state.json` | CPUI 侧栏计数与收藏页、舞台 ♥ 状态、独立网页版面板 |
| 观看历史与进度 | 舞台播放时周期上报 + 暂停/切换/结束时的 `progress` | `POST /api/progress` → `state.json` | CPUI 历史页、网页版历史面板 |
| 设置（SESSDATA / 舞台渲染画质 / 舞台炫光 / 自动旋转 / 视频清晰度（含扩展档位）/ 弹幕开关、不透明度、字号、速度、密度、显示区域 / 下载目录 `download_dir` / 音量） | CPUI 设置页 / 网页版设置面板 / 放映厅清晰度菜单、弹幕设置面板与「炫光」快捷按钮 / 下载弹层 / 舞台音量滑块 | `POST /api/settings` → `state.json` | 启动时回灌 CPUI 与舞台（`settings` 消息；`video_quality` 变化且舞台在放映厅时按当前进度重载视频；`download_dir` 写入新任务的 `DownloadJob.dir`；`stage_glow` 经 `applyPublicSettings` 调 `engine.setGlow` + `cinemaOv.setGlow`，CPUI 侧同步 `pref_stage_glow`） |
| 下载任务队列 | 舞台/CPUI 发起 `POST /api/downloads*`，`DownloadManager` 在后台更新 | `<data_dir>/downloads.json` + 成片文件在任务 `dir` | CPUI 下载管理页、独立网页版下载管理页与放映厅下载弹层（WS `downloads` 广播 + `UiEvent::Downloads`） |
| 舞台在线状态 / 真全屏 | `/ws` 连接数边界 / CPUI `set_fullscreen` 与舞台 `request_fullscreen` | 内存（`fullscreen` 不持久化） | CPUI 顶栏/侧栏状态、舞台 `layout` 与 `fullscreen` 消息、画面内退出全屏按钮 |

- **谁持久化什么**：舞台侧的收藏切换由舞台自己 `POST /api/favorites` 后发 `favorite_changed`，CPUI 只同步 UI；CPUI 侧点 ♥ 则由 CPUI 写后端并发 `command set_favorite` 给舞台。
- **历史去重与上限**：`store.rs` 按 `bvid` 合并更新进度与时间，按最近观看排序，超过 60 条裁剪。
- **设置回灌**：`apply_snapshot` 会用 `/api/state` 的 `settings` 覆盖 CPUI 本地偏好（含 `pref_stage_glow`）并 `sync_settings_to_stage`（`stage_glow` 字段随 `settings` 消息推送），所以前端/网页版改设置必须走后端 `patchSettings`，否则会被下一次快照覆盖。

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

- **Rust 单元测试**（`cargo test --lib`，43 项）：协议分区唯一性/覆盖度（23 个主入口 + 128 个二级分区、主分区与 `sub-<tid>` 双向可解析）、SESSDATA 脱敏、清晰度预设与 qn 双向映射（含扩展档位）、完整清晰度目录与 HDR / 杜比视界 / 8K / 4K / 60帧 徽标及 `merge_playable`（`quality_catalog_lists_full_tiers_and_hdr_flags`，含 DASH 带音轨可合流、无音轨不可合流用例）、旧版 state.json 新设置字段默认值（含 `stage_glow` 默认 `true`）、WBI 参数编码（保留 `-._~`、中文 URL 编码、参数排序）、北京时间日期换算与 `newlist_rank` 卡片解析、父分区卡片按 `tname` 过滤（含改名别名）、PGC ep_id 解析与试看/备用源/DASH 按期望清晰度回退、URL 白名单/规范化、`util` 格式化与 HTML 清理、`store` 持久化/历史裁剪/设置归一化与钳制（含 `download_dir` 裁剪、扩展 `video_quality`、`stage_glow` 开关持久化）、下载管理器（文件名清理与重名去重、下载目录解析、`downloads.json` 中断任务标记与持久化、`BILISTAGE_FFMPEG` 探测）、实时混流与合流缓存管理器（安全缓存键校验、命中磁盘成片的 `done` 状态与非法 id 拒绝、启动清理遗留 `.part` / `.live.part` / `.merge.mp4`、任务状态活跃判定、`mse_mime_for` codec 拼接、`get_or_start_live` 进度状态与 `live_path`、`live_stream` 尾随增长文件直至完成（分两段写入的 tokio 测试）、任务出错时 `live_stream` 返回流错误）、`/api/merged` Range 解析（`start-end` / 开区间 / 越界截断 / 非法 416）、`Hub` 连接边界与广播等。
- **前端类型检查**：`npm run build` 内含 `tsc --noEmit`（由 `package.json` 的 build 脚本执行）与 Vite 产物压缩。
- **实机联调**：
  - WebView2 通过 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9229` 暴露 CDP，可读取 `window.__BILISTAGE__` 状态、截图、验证 GPU 渲染器、播放时间推进与错误为空；
  - CPUI 窗口通过 `PrintWindow(hwnd, hdc, PW_RENDERFULLCONTENT)` 在 150% DPI 下捕获完整原生界面（WebView2 子窗口不在其中，属捕获 API 限制）；
  - 独立网页版用无头 Edge（`--headless=new --remote-debugging-port=9333`）验证 GPU WebGL 渲染、面板交互与搜索；
  - 合流播放（v1.4）实测（独立网页版 + 本地服务 `--web --port 17861`）：480P DASH 从 `/api/play?merge=1` 返回 `merge` 进度 → 轮询到 `done` → 再次请求返回 `/api/merged/…mp4` 并在 3D 曲面巨幕播放（加载遮罩显示「正在合流 清晰 480P」细进度条与阶段）；`Range: bytes=0-99` 返回 206 / `Content-Range: bytes 0-99/32106235`；拖动到 120s 后继续播放正常（Range 分段读取）；缓存命中时直接秒开；模拟合流档位解码失败后自动回退到 `auto` 单文件（720P）并保持进度播放；720P↔480P 切换、清晰度菜单「合流」标签与 note、非合并模式目录 note、未知 id 404 均已验证（截图 `shots/31`–`33`）；
  - 实时混流（v1.5）实测（独立网页版 + `--web --port 17861` + 本机 ffmpeg，测试稿件 `BV1BybT64E12` 480P DASH）：`/api/play?...&quality=32&merge=1` 返回 `live`（mime `video/mp4; codecs="avc1.64001F,mp4a.40.2"`，计划时长 308s）；`/api/live/<id>.mp4` HTTP 200 `video/mp4` chunked，约 1.2s 首字节、约 3.5s 传完 31.9MB live.part；无头 Edge 中 blob MSE 播放起播约 1.2–1.8s（二次时间线 `playing=true` 1214ms、`currentTime>0.3` 1832ms），播放条提前显示 `05:08`，拖动到 200s / 30s 继续播放，缓存封装完成后（成片 32,106,287B）重开同档位命中 `/api/merged/…mp4` 并 1.2s 内从 120s 续播；模拟 `MediaSource.isTypeSupported=false` 时自动走等待路径（遮罩「正在合流 清晰 480P」进度条，轮询完成后播放）；拦截 `/api/live/` 返回 500 时自动回退 `quality=auto` 单文件 720P 播放并 toast；截图 `shots/34`–`38`；
  - 舞台炫光开关（v1.6）实测（独立网页版 + `--web --port 17862`，无头 Edge + CDP 脚本）：默认 `stage_glow=true`，探索页 `engine.glow=true`、`explore.bloomPass.enabled=true`、`explore.haloMesh.visible=true`；设置页点击「舞台炫光」开关后即时 `engine.glow=false`、探索页 `bloomPass.enabled=false` 且 `haloMesh.visible=false`、`/api/settings` 返回 `stage_glow=false`；刷新页面后仍保持关闭且探索页 Bloom/光晕均关；在关闭状态下进入放映厅播放 480P 实时混流，`CinemaScene.bloomPass.enabled=false`、`haloMesh.visible=false`，底部按钮显示「炫光 关」；点击底部「炫光」按钮播放中即时恢复 `bloomPass.enabled=true`、`haloMesh.visible=true` 并 toast「舞台炫光已开启」，再点一次即时关闭并 toast「舞台炫光已关闭」，`/api/settings` 同步 `true/false`；截图 `shots/39`–`44`；
  - MSE 流控与高清档位切换修复（v1.6.1）实测（独立网页版 + `--web --port 17872` + 本机 ffmpeg + 用户设置副本登录态，测试稿件 `BV1BybT64E12` 4K qn120 DASH：308s / 743,932,624B / 约 19 Mbps）：修复前起播即 `appendBuffer` 抛 `QuotaExceededError: The SourceBuffer is full`（旧 `evictOldBuffer` 在 `currentTime≈0` 时 `cutoff - start < 5` 拒绝回收）→ `onCinemaError` 回退 `quality=auto&merge=0` → 清晰度菜单中 4K/HDR/480P 变禁用并显示「仅下载可用（需 ffmpeg 合流播放）」，再次点 4K 复现同样回退。修复后：4K 实时混流起播 1.5s `playing=true`，55 秒长播 `currentTime` 23→73s 持续推进、缓冲窗口始终约 15s（如 `[65.05, 80.01]`）、无报错无 toast；切换到 720P 再切回 4K 两次均 `playing=true` 且菜单 4K 可点显示「实时混流」；拖动到 150s / 280s 在 ffmpeg 流追上后继续播放（`t=298.12` `playing=true`，缓冲 `[270.6, 307.7]`）；模拟 `onCinemaError` 回退到 720P `merge=0` 后菜单 4K 仍可点（不再含「需 ffmpeg」文案），直接点击 4K 触发 `/api/play?...quality=qn120&merge=1` 并命中 `/api/merged/<id>.mp4` 从原进度续播；720P 顶部徽标不再误显 HDR；截图 `shots/45`–`47`；
  - 放映厅粒子不遮挡播放区（v1.6.2）实测（独立网页版 + `--web --port 17874` + 无头 Edge CDP，`BV1BybT64E12` 480P 合流缓存播放，`glow=true`）：曲面银幕 `uScreenRect = [-0.8129, -0.7477, 0.8129, 0.9052]`、平面银幕 `[-0.7043, -0.6733, 0.7043, 0.7592]`；隐藏会动画的弹幕 / 覆盖层 DOM 并暂停引擎与视频后固定帧手动 `render`，仅在「显示微尘 / 隐藏微尘」间切换并抓取 1920×1080 截图做逐像素阈值（>2）对比：**银幕实际内框内（扣除 0.02 保护区）差异像素均为 0**（曲面与平面都无任何微尘落在播放区），画布内银幕外围差异像素曲面 9,229、平面 10,793（微尘只存在于边带）；实拍 `shots/48`（曲面 480P 播放，左右与下方边带可见微尘、播放区干净）、`shots/49`（平面银幕同样无遮挡）；`layoutDust` 在全弯曲面下生成 300 个粒子，质量档位绘制数量为低 165 / 均衡 300 / 高 300（钳制到 `dustMax`）；
  - release 单文件版用 `--web --port 17861` 验证内嵌前端与热门/搜索接口。
- `shots/` 内截图即上述验证的真实产物。`00-overview-*.jpg` 是原生壳截图与对应 1722×1065 舞台截图的拼合预览（原因见 README 说明）。

---

## 12. 已知取舍

1. **WebView2 依赖**：Win11 自带；缺失时可退回浏览器独立网页版。
2. **CPUI 与 WebView2 是两个窗口**：缩放、拖动由 `stage-host` 每 16ms 轮询对齐；极少数情况下拖动窗口边缘可能看到 1 帧延迟，属于双窗口方案的固有代价。
3. **播放以 html5 单文件为默认，DASH 高清档位走实时混流 + 自动缓存（v1.4 / v1.5）**：默认与匿名场景仍走 `platform=html5&high_quality=1` 单文件 MP4，换取零依赖与稳定 720P；UGC 走 `/x/player/playurl`，PGC 自动回退 `/pgc/player/web/playurl`，DASH 仅在播放端没有 `durl` 时作为无声兜底。清晰度目录用 `fnval=4048` 如实探测全部档位（含 8K / 杜比视界 / HDR / 4K / 1080P60 等）与权限标记；对于仅 DASH 提供音视频流的档位（匿名 480P、登录后的 1080P60 / 4K / HDR 等），检测到 ffmpeg 时 `/api/play?merge=1` 会启动 ffmpeg 边下边混 fMP4 实时流（`/api/live/<id>.mp4`），前端优先用 MSE 边收边播（约 1–2 秒起播、支持拖动与完整时长显示），同时后台封装为 faststart MP4 缓存（`data/merge/`，默认上限 2 GiB），之后命中 `/api/merged/` 秒开；浏览器不支持该编码的 MSE 时退回轮询等待封装完成（进度可见）；实时流/合流成片若无法解码或合流计划失败，前端自动回退到 `auto` 单文件档位并提示。匿名用户可直接播放/下载 720P 单文件与 480P 实时混流档位，更高档位按上游实际返回与权限解锁。
4. **弹幕来自热门评论**：没有接入实时弹幕流（需要 protobuf/gRPC 与更复杂的协议），用热门评论模拟漂浮弹幕，观感与离线可复现性更好。
5. **媒体代理不做磁盘缓存，下载与合流缓存才落盘**：普通播放走 `/api/media` Range 透传，不落盘；图片为内存 Map 缓存，重启即清。用户显式发起的下载任务把成片写入下载目录（默认 `<data_dir>/downloads`），任务队列在 `downloads.json`；放映厅播放 DASH 档位时的实时缓冲 `<id>.live.part` 与封装成片 `<id>.mp4` 缓存在 `<data_dir>/merge/`（按缓存键命名、成片超上限按 mtime 淘汰、启动时清理遗留 `.part`/`.merge.mp4`，`.live.part` 成功后 45 秒自动删除，目录可随时清空，不会影响下载记录）。
6. **ffmpeg 是实时混流播放、合流缓存与 DASH 下载的可选外部依赖**：单文件 MP4 播放与界面浏览不依赖 ffmpeg；实时混流播放、合流缓存与 DASH 档位下载需要本机 ffmpeg（自动探测或 `BILISTAGE_FFMPEG`），缺失时对应 DASH 档位不可合流播放/下载并在界面提示，单文件档位不受影响。MSE 实时流为顺序追加，拖动到未缓冲区域需等待数据追上；v1.6.1 起播放器主动限制前方缓冲（约 30 秒 / 96 MiB）并在播放推进时回收旧缓冲，配额不足先回收重试而非直接报错回退；长片段离线使用仍建议「下载」落盘。
7. **真全屏依赖宿主能力**：独立网页版用浏览器 Fullscreen API（需用户手势，可能被浏览器策略拒绝而退回 CSS 全屏）；CPUI 由原生壳切无边框全屏并与 WebView2 舞台双窗口对齐，锁定/多屏切换时由系统窗口行为决定落点，退出全屏在 `Esc` 链路的最前层。