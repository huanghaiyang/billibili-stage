# BiliStage 接口参考（REST + WebSocket）

本地服务默认监听 `127.0.0.1` 的随机端口（桌面模式端口写在 `logs/app.log`）；`--web --port N` 可固定端口（默认 17860）。所有响应为 JSON（图片与视频代理除外），错误统一为：

```json
{ "error": "错误描述" }
```

上游/B 站请求失败返回 `502`，参数错误返回 `400`。CORS 为宽松模式（`CorsLayer::permissive()`），方便 Vite 开发服务器与独立网页版访问。

---

## 1. 数据类型

### VideoCard

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `bvid` | string | BV 号 |
| `aid` | u64 | av 号 |
| `cid` | u64? | 视频 cid（部分接口返回） |
| `title` / `desc` | string | 标题、清理后的简介 |
| `pic` | string | 封面 URL（https 规范化） |
| `author` / `author_face` / `mid` | string / string / u64 | UP 主昵称、头像、UID |
| `duration` | u32 | 时长（秒） |
| `pubdate` | i64 | 发布时间戳（秒） |
| `tid` / `tname` | u32 / string | 分区 ID / 名称 |
| `view` / `danmaku` / `like` / `reply` / `favorite` / `coin` / `share` | u64 | 统计数字 |
| `rcmd_reason` | string | 推荐理由 / 热门标签 |
| `score` | u32 | 排行分数（有则返回） |

### PublicSettings

`sessdata_set: bool`、`sessdata_tail: string`（SESSDATA 末 6 位）、`stage_quality: "high" | "balanced" | "low"`（3D 舞台渲染画质）、`stage_glow: bool`（v1.6 舞台炫光：是否启用 Bloom 辉光后处理与银幕 / 小电视背后光晕，默认 `true`）、`auto_rotate: bool`、`danmaku: bool`、`volume: f64`（0–1）、`video_quality: string`（视频清晰度偏好：`auto` / `1080` / `720` / `480` / `360`，v1.3 也接受扩展值 `qn125` / `qn126` / `qn120` / `qn116` / `qn112` / `136` / `HDR` / `DV` / `4K` / `1080P60` / `1080P+` / `8K` 等）、`danmaku_opacity: f64`（0.3–1.0）、`danmaku_scale: f64`（0.7–1.6）、`danmaku_speed: f64`（0.5–2.0）、`danmaku_density: "sparse" | "normal" | "dense"`、`danmaku_area: "full" | "half"`（弹幕显示区域）、`download_dir: string`（下载保存目录，空字符串表示默认 `<data_dir>/downloads`）。旧版 `state.json` 缺字段时自动用默认值补齐（`stage_glow` 缺省为 `true`；`auto / 0.85 / 1.0 / 1.0 / normal / full / ""`）。

### StateSnapshot

```json
{
  "favorites": [VideoCard],
  "history": [{ "video": VideoCard, "progress": 74.6, "duration": 299.5, "watched_at": 1798290000 }],
  "settings": PublicSettings,
  "account": { "logged_in": false, "uname": "", "mid": 0, "face": "", "level": 0 },
  "data_dir": "D:\\sgames\\bili-stage\\.runtime\\data",
  "version": "1.6.0"
}
```

---

## 2. REST API

| 方法 | 路径 | 查询 / 请求体 | 返回 |
| --- | --- | --- | --- |
| GET | `/api/health` | — | `{ ok: true, name: "BiliStage", version, port, stage_clients }` |
| GET | `/api/categories` | — | `{ groups: [CategoryGroup] }`（全量分区树，见 2.1） |
| GET | `/api/feed` | `category`（默认 `popular`）、`refresh`（`true/false`，默认 false） | `FeedResponse` |
| GET | `/api/search` | `q`（必填）、`page`（默认 1） | `SearchResponse` |
| GET | `/api/video` | `bvid` | `VideoDetail` |
| GET | `/api/play` | `bvid`、`cid`（可选，默认取详情中的 cid）、`quality`（可选：`auto` / `1080` / `720` / `480` / `360`，或扩展写法 `qn125` / `HDR` / `DV` / `4K` / `1080P60` / `1080P+` / `8K` 等）、`qn`（可选，B 站清晰度编号 16–127，优先于 `quality`）、`merge`（可选，`1/true/yes` 开启合流 / 实时混流播放，见 2.4） | `PlayInfo`（含完整 `qualities` 清晰度目录与 HDR / 杜比视界 / 8K / 4K / 60帧 / 杜比音效 标记，以及实时混流 `live` / 合流进度 / 本地成片信息，见 2.4；UGC 稿件失败或为空时自动识别 PGC `ep_id` 改走番剧接口；非法 `quality` 返回 `400 不支持的清晰度`） |
| GET | `/api/live/{name}` | — | 实时混流 fMP4 流（`name` 为 `<缓存键>.mp4`，`200`、`Content-Type: video/mp4`、`Accept-Ranges: none`、chunked 无 `Content-Length`，随 ffmpeg 输出持续追加；缓冲不存在返回 404，见 2.10） |
| GET | `/api/merge/{id}` | — | `MergeProgress`（实时混流 / 合流任务状态与进度，见 2.4 / 2.10；未知 `id` 返回 404） |
| GET | `/api/merged/{name}` | 请求头 `Range` 可选 | 封装后的合流成片 MP4 本地流（200 / 206 / 416；`name` 为 `<缓存键>.mp4`，非法或不存在返回 404） |
| GET | `/api/downloads` | — | `DownloadsResponse`（任务列表、保存目录、ffmpeg 可用性、进行中任务数，见 2.9） |
| POST | `/api/downloads` | `DownloadRequest`：`bvid`（必填）、`cid?`、`title?`、`author?`、`cover?`、`quality?`（同 `/api/play` 的扩展写法，缺省 `auto`）、`qn?`（优先于 `quality`） | 新建的 `DownloadJob`（立即返回，后台异步下载；进度通过 WS 广播） |
| POST | `/api/downloads/cancel` | `{ "id": string }` | `DownloadsResponse`（取消进行中或排队中的任务；不存在或已结束返回 400） |
| POST | `/api/downloads/retry` | `{ "id": string }` | `DownloadsResponse`（以原清晰度 / 自动偏好重建并启动任务） |
| POST | `/api/downloads/remove` | `{ "id": string, "delete_file?": bool }` | `DownloadsResponse`（移除任务记录；`delete_file=true` 同时删除已落盘的成片文件） |
| POST | `/api/downloads/reveal` | `{ "id"?: string }`（空体或空对象打开下载目录，带 `id` 则在资源管理器中定位到该任务文件或目录） | `{ "ok": bool, "dir"?: string, "error"?: string }` |
| GET | `/api/related` | `bvid` | `{ items: [VideoCard] }` |
| GET | `/api/comments` | `aid` 或 `bvid`（二选一） | `CommentsResponse` |
| GET | `/api/state` | — | `StateSnapshot` |
| GET | `/api/settings` | — | `PublicSettings` |
| POST | `/api/settings` | `SettingsPatch`（所有字段可选） | `StateSnapshot` |
| POST | `/api/favorites` | `{ video: VideoCard, favorited: bool }` | `StateSnapshot` |
| POST | `/api/progress` | `{ video?: VideoCard, bvid: string, progress: f64, duration: f64 }` | `{ ok: bool }` |
| DELETE | `/api/history` | — | `StateSnapshot` |
| DELETE | `/api/history/item` | `bvid` | `StateSnapshot` |
| GET | `/api/img` | `u`（白名单图片 URL）、`w`（默认 640）、`h`（默认 360） | `image/jpeg` |
| GET | `/api/media` | `u`（白名单视频 URL）、`b`（可选，备用 CDN 直链，`\|` 分隔且各自 URL 编码）、`bv` / `cid` / `seg`（可选，直链过期时用于重新解析）、`qn`（可选，重新解析时沿用同一清晰度，16–127，默认 80）、请求头 `Range` 可选 | MP4 流（200 / 206） |
| GET | `/ws` | — | WebSocket 升级（见第 3 节） |
| GET | 其他任意路径 | — | 前端静态资源（找不到回退 `index.html`） |

### 2.1 `GET /api/feed` 与 `GET /api/categories`

**全量分区**：共 23 个主入口 = `popular`（热门）+ `all`（全站排行）+ 21 个主分区，21 个主分区下共 **128 个二级分区**。已发布版本中的分区 id（`popular/all/animation/music/game/knowledge/digital/film/food`）保持不变；`digital` 按 B 站 v1 分区表（rid 188）显示为「科技」。二级分区 id 统一为 `sub-<tid>`。

| 主分区 id | 名称 | B 站 rid | 拉取方式 | 二级分区数 |
| --- | --- | --- | --- | --- |
| `popular` | 热门 | — | `popular` 接口 | 0 |
| `all` | 全站排行 | 0 | `ranking/v2` | 0 |
| `animation` | 动画 | 1 | `ranking/v2` | 8 |
| `bangumi` | 番剧 | 13 | 近期热门 `newlist_rank` → `newlist` | 4 |
| `guochuang` | 国创 | 167 | 近期热门 `newlist_rank` → `newlist` | 5 |
| `music` | 音乐 | 3 | `ranking/v2` | 12 |
| `dance` | 舞蹈 | 129 | `ranking/v2` | 7 |
| `game` | 游戏 | 4 | `ranking/v2` | 8 |
| `knowledge` | 知识 | 36 | `ranking/v2` | 8 |
| `digital` | 科技 | 188 | `ranking/v2` | 5 |
| `sports` | 运动 | 234 | `ranking/v2` | 6 |
| `car` | 汽车 | 223 | `ranking/v2` | 8 |
| `life` | 生活 | 160 | `ranking/v2` | 8 |
| `food` | 美食 | 211 | `ranking/v2` | 5 |
| `animal` | 动物圈 | 217 | `ranking/v2` | 6 |
| `kichiku` | 鬼畜 | 119 | `ranking/v2` | 5 |
| `fashion` | 时尚 | 155 | `ranking/v2` | 4 |
| `information` | 资讯 | 202 | 近期热门 `newlist_rank` → `newlist` | 4 |
| `ent` | 娱乐 | 5 | `ranking/v2` | 7 |
| `film` | 影视 | 181 | `ranking/v2` | 8 |
| `documentary` | 纪录片 | 177 | `ranking/v2` | 4 |
| `movie` | 电影 | 23 | `ranking/v2` | 4 |
| `tv` | 电视剧 | 11 | `ranking/v2` | 2 |

**数据源与降级链**

- `popular`：B 站 `/x/web-interface/popular`，最多 24 条。
- `ranking`（主分区 / `all`）：`/x/web-interface/ranking/v2?rid={rid}&type=all`，最多 24 条；返回空或失败时（番剧 13、国创 167、资讯 202 没有排行榜），先试 `/x/web-interface/newlist_rank?...&cate_id={rid}` 近 7 天热门，不足 12 条再退回 `/x/web-interface/newlist?rid={rid}` 最新投稿。
- `zone`（二级分区）：`/api/feed` 的 `kind` 为 `"zone"`，`label` 为二级分区名，`blurb` 形如「动画 · 二级分区」。服务端按以下顺序合并：
  1. `newlist_rank?search_type=video&view_type=hot_rank&order=click&cate_id={tid}&page=1&pagesize=24&time_from=YYYYMMDD&time_to=YYYYMMDD`（北京时间）：先取近 7 天，条目不足 12 条再取近 30 天；
  2. 二级分区 `newlist?rid={tid}` 最新投稿 + 父主分区热门池（`ranking/v2` 100 条 + `newlist` 50 条）按 `tname` 过滤的候选（含改名别名：手办·模玩←模玩·周边、野生技术协会←野生技能协会、华语电影←国产电影）；
  3. 取 1 与 2 中条目更多的一组；仍为空时退回旧接口 `/x/web-interface/ranking/region?rid={tid}`；
  4. 全部为空时返回空列表，`note` 为「该分区暂时没有可展示的视频，换一个分区试试」。
- 服务端缓存 180 秒（空结果不缓存）；`refresh=true` 强制重新拉取。网络失败时返回上次缓存并把 `source` 改为 `"cache"`、`note` 标明原因。

```json
{
  "category": "popular",
  "kind": "popular",
  "label": "热门",
  "blurb": "全站正在流行",
  "items": [VideoCard, ...],
  "fetched_at": 1798290000,
  "source": "bilibili",
  "note": null
}
```

#### `GET /api/categories`

返回完整分区树，供 CPUI 侧栏与独立网页版动态渲染（含图标键与每个主分区下的二级分区）：

```json
{
  "groups": [
    {
      "id": "popular", "label": "热门", "rid": 0, "kind": "popular",
      "blurb": "全站正在流行", "icon": "flame", "subs": []
    },
    {
      "id": "all", "label": "全站排行", "rid": 0, "kind": "ranking",
      "blurb": "全站综合榜", "icon": "star", "subs": []
    },
    {
      "id": "animation", "label": "动画", "rid": 1, "kind": "ranking",
      "blurb": "手书 · MAD · 动漫杂谈", "icon": "film",
      "subs": [
        { "id": "sub-24", "label": "MAD·AMV", "tid": 24, "blurb": "动画 · 二级分区" },
        { "id": "sub-25", "label": "MMD·3D", "tid": 25, "blurb": "动画 · 二级分区" }
      ]
    }
  ]
}
```

- 数组顺序与 B 站 v1 分区表一致：`popular`、`all`、21 个主分区（共 23 项），`subs` 合计 128 项。
- `icon` 为 CPUI / 前端共用的图标键（`flame`、`star`、`film`、`playSquare`、`sparkle`、`music`、`musicNote`、`rocket`、`lightbulb`、`cpu`、`award`、`truck`、`sun`、`coffee`、`heart`、`zap`、`palette`、`globe`、`smile`、`video`、`book`、`monitor`）。
- 二级分区同样可直接传给 `/api/feed?category=sub-<tid>`；例如 `sub-24`（MAD·AMV）、`sub-210`（手办·模玩）、`sub-185`（国产剧）、`sub-252`（仿妆cos）、`sub-71`（综艺）。

### 2.2 `GET /api/search`

WBI 签名搜索（`search_type=video`），每页 20 条，标题中的高亮标签已清除。

```json
{ "keyword": "ffmpeg 教程", "page": 1, "pages": 50, "total": 1000, "items": [VideoCard, ...] }
```

### 2.3 `GET /api/video` → `VideoDetail`

```json
{
  "video": VideoCard,
  "cid": 123456789,
  "pages": [{ "cid": 123456789, "page": 1, "part": "P1", "duration": 299 }],
  "desc": "完整简介",
  "tags": ["编程", "FFmpeg"],
  "fetched_at": 1798290000
}
```

### 2.4 `GET /api/play` → `PlayInfo`

`urls` 已重写为本地代理地址（`http://127.0.0.1:{port}/api/media?u=...&bv=...&seg=0&qn=80&cid=...&b=...`），可直接交给 `<video>` 播放；`segments` 为每段时长（秒）。`b` 为同一分段的备用 CDN 直链（`|` 分隔、各自 URL 编码），仅供媒体代理内部容错使用。

清晰度参数：`quality` 支持 `auto`（默认，qn=80 让 B 站返回当前可得最高档）、`1080`（qn=80）、`720`（qn=64）、`480`（qn=32）、`360`（qn=16）；v1.3 也接受扩展档位 `qn112` / `qn116` / `qn120` / `qn125` / `qn126` / `qn127`，以及别名 `HDR`（125）、`DV` / `DOLBY`（126）、`8K`（127）、`4K`（120）、`1080P60`（116）、`1080P+`（112）、`1080P`（80）、`720P`（64）、`480P`（32）、`360P`（16）；或直接传 `qn`（16–127，优先于 `quality`）。`PlayInfo.quality` 与 `quality_label` 始终是**上游实际下发**的档位（例如匿名完整 PGC 剧集选 1080 也会被 B 站降为 360P），`accept_quality / accept_description` 给出当前稿件可选的档位列表。DASH 兜底流会按期望 `qn` 选择不超过它的最高 AVC 档位（没有时取最接近的高档），并同步更新 `quality` 与标签。

**完整清晰度目录（`qualities`）**：`/api/play` 返回前会额外用 PC 端元数据（`fnval=4048`，携带当前登录 Cookie）探测一次清晰度目录，与此次实际播放结果合并，得到 `QualityOption` 列表（按 `qn` 降序）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `qn` | u32 | B 站清晰度编号（16/32/64/80/112/116/120/125/126/127） |
| `label` / `short` / `description` / `format_label` / `superscript` | string | 展示名、短名（360P / 720P / 1080P / 4K / HDR / 杜比视界 / 8K）、`accept_description`、`support_formats.new_description`、角标（如「高码率」「60帧」） |
| `codecs` | string[] | 该档位可用编码（`avc1` / `hvc1` / `av01` / `dvh1`） |
| `hdr` / `dolby_vision` / `eight_k` | bool | 是否 HDR 真彩 / 杜比视界 / 8K |
| `playable` | bool | 当前登录态下能否直接播放（v1.5：在 `/api/play?merge=1` 且检测到 ffmpeg 时，仅 DASH 提供的档位只要 `merge_playable` 即为 `true`（走实时混流或命中缓存）；其余情况为单文件 MP4 / 现有播放链路可播。v1.6.1 前端菜单：当 `/api/downloads.ffmpeg=true` 且 `merge_playable=true` 时，即使当前响应来自 `merge=0` 回退链路（`playable=false`）也会显示为可点击的「实时混流」） |
| `merge_playable` | bool | 该档位是否具备合流 / 实时混流条件（`needs_merge && downloadable && DASH 有音轨 && 非试看越权档位`）；与 ffmpeg 是否可用无关，是否可点播由 `playable` + `note` 体现 |
| `downloadable` | bool | 当前登录态下能否下载此档（durl 单文件直下，或 DASH 视频流 + 音频流合并） |
| `needs_merge` | bool | 下载是否需要 ffmpeg 音视频合流（仅 DASH 提供该档位） |
| `note` | string | 不可用原因或播放/下载方式提示，取值随请求与 ffmpeg 可用性变化：可合流档位（`merge_playable=true`）在 `/api/play?merge=1` 且检测到 ffmpeg 时为「实时混流播放（边下边混，首次自动缓存）」；未带 `merge=1` 且检测到 ffmpeg 时为「需合流播放（/api/play?merge=1）」；未检测到 ffmpeg 时，可走无声兜底流的档位为「当前为无声兜底流；安装 ffmpeg 可合流播放」，其余为「需安装 ffmpeg 才能合流播放（仍可下载）」；其他档位为「需登录」「需大会员」「需登录 · 大会员」等 |
| `tags` | string[] | 徽标：`HDR` / `杜比视界` / `4K` / `8K` / `60帧` / `高码率` / `杜比音效` |

`PlayInfo` 同时在顶层汇总：`qualities: QualityOption[]`、`hdr: bool`、`dolby_vision: bool`、`dolby_audio: bool`、`support_tags: string[]`。PGC 试看稿件的高档位若超出当前账号试看权限，会保留在目录中但 `playable/downloadable=false`、`note="需大会员"`（需要登录时含「需登录」），仅 `qn <= 实际 quality` 的档位可播可下。若元数据探测失败不影响正常播放，`qualities` 至少包含当前实际档位。

**合流 / 实时混流播放（`merge=1`，v1.4 起，v1.5 增实时混流）**：请求带 `merge`（`1` / `true` / `yes`）时，后端用同一份 playurl / 探测结果得到播放计划 `PlaybackPlan`：

- 若最佳计划是**单文件**（如 `auto` 选中的单文件 MP4，或所选档位有 durl）：响应与普通请求一致，`merged=false`、无 `merge`/`live` 字段，`urls` 为 `/api/media?...` 本地代理。
- 若最佳计划是 **DASH 分离音视频流**且检测到 ffmpeg：
  - 若该缓存键的封装成片 `<id>.mp4` 已存在：`merged=true`、`urls=["http://127.0.0.1:{port}/api/merged/{id}.mp4"]`、`size` 为成片实际字节数、`segments=[实际时长]`、`format="mp4"`、`hdr/dolby_vision` 取实际档位，`merge` 与 `live` 均省略。
  - 否则启动或复用同一个实时混流任务（缓存键 `<bvid>-<cid>-<qn>-<md5(codecs/size/bandwidth/audio/duration) 前 10 位>`）：后端用 ffmpeg 将 DASH 视频流 + 音频流边下边混为 fragmented MP4，写入 `<data_dir>/merge/<id>.live.part` 并经 `/api/live/<id>.mp4` 持续流出。首次请求返回 `merged=false`、`urls=[]`、`merge=MergeProgress`（`status` 为 `preparing` / `streaming` / `downloading` / `merging` / `done` / `error`，含 `phase / progress / downloaded / total / speed / error / quality / quality_label`），当 MSE MIME 可构造时同时返回 `live=LiveStreamInfo`：
    - **支持 MSE 的前端**：直接 `video.src = live.url` 的 `MediaSource` 边收边播（无需轮询等待封装），用 `live.duration` 提前显示完整时长，`GET /api/merge/{id}` 仅作状态参考。v1.6.1 起 MSE 播放器自带流控：前方最多缓存约 30 秒且估算缓冲 ≤96 MiB，超限暂停读取 `/api/live`（HTTP 背压）并在播放推进时回收旧缓冲；`QuotaExceededError` 先回收旧缓冲并调低水位重试，不再让 4K 等高码率档位在起播阶段撑爆 SourceBuffer 配额。
    - **不支持该 MSE 编码时**：前端轮询 `GET /api/merge/{id}` 直到完成，再重新请求 `/api/play?...&merge=1` 拿到 `/api/merged/<id>.mp4`（`merged=true`、`live` 省略）。
  - 实时流读完后任务进入 `merging`，用 ffmpeg 无损 remux 为带 `+faststart` 的 `<id>.mp4`（先写 `<id>.final.part` 再 rename），`status=done` 后再次请求 `/api/play?...&merge=1` 即命中缓存；`.live.part` 成功后保留 45 秒供尾部读取再删除，失败立即删除。
- 若未检测到 ffmpeg：即使带 `merge=1` 也不做合流，直接走原单文件 / 无声 DASH 兜底链路；`qualities` 中对应项 `playable=false`，`note` 说明需要安装 ffmpeg（仍可下载）。若解析合流计划失败（例如该档位的 DASH 流没有可用音轨，或上游不返回任何可用流），`/api/play?merge=1` 返回 502 错误，前端收到后自动回退到 `quality=auto&merge=0` 的单文件播放并 toast 提示。
- `auto` 语义：`quality=auto`（或空 / `qn=0`）时匿名优先选 720P 单文件；已登录时会在单文件与 DASH 中取 `qn` 更高者，最高档可能因此触发合流 / 实时混流。显式档位（如 `720`、`480`）则只按该档位选择播放计划，当该档位只有 DASH 时走实时混流。

顶层新增字段（v1.4 起，`live` 为 v1.5）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `merged` | bool | 当前 `urls` 是否指向本地合流成片（`/api/merged/<id>.mp4`） |
| `merge` | `MergeProgress?` | 仅合流 / 实时混流任务尚未完成或失败时出现；已完成或非合流播放时省略 |
| `live` | `LiveStreamInfo?` | v1.5：DASH 实时混流（MSE fMP4）播放信息，仅实时任务活跃且能构造 MSE MIME 时出现；命中缓存、等待封装完成或单文件播放时省略 |

`LiveStreamInfo`：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | string | 合流缓存键（与 `/api/merge/{id}`、`/api/live/{id}.mp4`、`/api/merged/{id}.mp4` 相同） |
| `url` | string | 实时 fMP4 流地址 `http://127.0.0.1:{port}/api/live/{id}.mp4`（chunked，持续增长） |
| `mime` | string | MSE `SourceBuffer` MIME，如 `video/mp4; codecs="avc1.64001F,mp4a.40.2"`（由 DASH 音视频流 codecs 拼出，前端先以 `MediaSource.isTypeSupported(mime)` 判断） |
| `duration` | f64 | 视频时长（秒），用于 `MediaSource.duration`，未元数据前即可显示完整时长与拖动范围 |
| `quality` / `quality_label` | u32 / string | 实际播出的清晰度编号与展示名 |

`MergeProgress`：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | string | 合流缓存键（即后述 `/api/merge/{id}` 与 `/api/merged/{id}.mp4` 中的 ID，仅含字母数字与 `-_.`） |
| `status` | string | `preparing` 准备 / `streaming` 实时混流传输中（ffmpeg 边下边混输出 fMP4） / `downloading` 兼容旧状态（下载音视频流） / `merging` ffmpeg 封装 faststart 成片中 / `done` 已完成 / `error` 失败 |
| `phase` | string | 中文阶段说明（如「准备实时混流任务…」「实时混流传输中…」「封装本地缓存成片…」） |
| `progress` | f64 | 0.0–1.0 总进度（实时传输阶段按已写入字节 / 估算总字节映射到 0.01–0.94，封装缓存阶段约 0.95+） |
| `error` | string | 失败原因（仅 `error` 时有） |
| `quality` / `quality_label` | u32 / string | 合流成片对应的清晰度编号与展示名（如 480 →「清晰 480P」） |
| `downloaded` / `total` | u64 | 已写入 / 预计总字节（实时传输阶段有效；预计值优先取 DASH 音视频流大小之和，缺失时用 `total_hint` 即单文件估计大小兜底） |
| `speed` | u64 | 实时传输速度（字节/秒） |

解析顺序：

1. UGC 稿件：`/x/player/playurl?fnval=16` → 失败或 `durl` 为空时去掉 `fnval` 再试（360P 单文件）→ 仍只有 DASH 时退回单条 AVC 视频流（标签追加 ` · 无声`）。
2. PGC 内容（番剧 / 国创 / 电影 / 电视剧 / 纪录片等）：`/api/play` 收到 UGC 接口的 `-404` 或空结果后，读取 `/x/web-interface/view` 的 `data.redirect_url` 提取 `ep_id`（如 `.../bangumi/play/ep342811`），改走 `/pgc/player/web/playurl`（`fnval=16` → 不带 `fnval` 的 360P 单文件 → DASH 兜底）。
3. 匿名访问 PGC 时若上游返回 `is_preview=1`，`duration` 取试看片段的实际时长，`quality_label` 追加 ` · 试看`；大会员专享无权限（`-10403`）返回明确的 502 错误信息。

`backups` 字段仅在后端内部流转（`#[serde(skip_serializing)]`），不会下发给前端。

```json
{
  "bvid": "BV1xx...",
  "cid": 123456789,
  "quality": 64,
  "quality_label": "高清 720P",
  "format": "mp4",
  "duration": 299,
  "urls": ["http://127.0.0.1:14574/api/media?u=https%3A%2F%2F..."],
  "segments": [299.0],
  "size": 12345678,
  "accept_quality": [64],
  "accept_description": ["高清 720P"],
  "logged_in": false,
  "qualities": [
    {
      "qn": 125, "label": "真彩 HDR", "short": "HDR", "description": "真彩 HDR",
      "format_label": "HDR 真彩", "superscript": "", "codecs": ["hvc1"],
      "hdr": true, "dolby_vision": false, "eight_k": false,
      "playable": false, "downloadable": false, "needs_merge": true,
      "note": "需登录 · 大会员", "tags": ["HDR"]
    },
    {
      "qn": 64, "label": "高清 720P", "short": "720P", "description": "高清 720P",
      "format_label": "高清 720P", "superscript": "", "codecs": ["avc1"],
      "hdr": false, "dolby_vision": false, "eight_k": false,
      "playable": true, "downloadable": true, "needs_merge": false,
      "note": "", "tags": []
    }
  ],
  "hdr": true,
  "dolby_vision": false,
  "dolby_audio": false,
  "support_tags": ["HDR"]
}
```

### 2.5 `GET /api/comments` → `CommentsResponse`

```json
{
  "total": 1234,
  "items": [
    { "id": 284001, "author": "UP主或用户", "avatar": "https://...", "message": "评论内容", "like": 123, "ctime": 1798280000, "is_up": false }
  ]
}
```

### 2.6 设置与状态写入

- `POST /api/settings` 请求体（`SettingsPatch`，字段均可省略）：

```json
{
  "sessdata": "可选，传空字符串清除",
  "stage_quality": "high",
  "stage_glow": true,
  "auto_rotate": true,
  "danmaku": true,
  "volume": 0.85,
  "video_quality": "auto",
  "danmaku_opacity": 0.85,
  "danmaku_scale": 1.0,
  "danmaku_speed": 1.0,
  "danmaku_density": "normal",
  "danmaku_area": "full",
  "download_dir": ""
}
```

  返回更新后的 `StateSnapshot`。`sessdata` 改变后会立即注入 B 站客户端。`stage_glow=false` 时前端立即停用探索页与放映厅的 `UnrealBloomPass` 并隐藏银幕 / 小电视背后的大光晕平面（不改变 `stage_quality` 档位、粒子、光束、弹幕与像素比）；`true` 时按画质档位恢复 Bloom 与光晕。新字段在存储层统一归一化/钳制：`video_quality` 支持 `auto/1080/720/480/360` 及扩展档位（`qn125`/`qn126`/`qn120`/`qn116`/`qn112`/`136`/`HDR`/`DV`/`4K`/`1080P60`/`1080P+`/`8K` 等，`1080p` 等写法归一，非法值回落 `auto`）；`danmaku_opacity` 钳制到 0.3–1.0、`danmaku_scale` 0.7–1.6、`danmaku_speed` 0.5–2.0（`NaN`/非有限值回落默认）；`danmaku_density` 只认 `sparse/normal/dense`（其余回落 `normal`）；`danmaku_area` 只认 `full/half`（其余回落 `full`）；`download_dir` 去除首尾空白并截断到最多 260 个字符（空字符串表示恢复默认 `<data_dir>/downloads`）。新任务创建时会把解析后的实际下载目录写入 `DownloadJob.dir` 并固定下来，后续改设置只影响新任务；如目录无法创建，任务会以明确错误结束。

- `POST /api/favorites`：`favorited=false` 表示取消收藏；`video.bvid` 为空时直接返回当前快照。
- `POST /api/progress`：`progress` 小于 0.5 秒的记录由调用方过滤；服务端按 `bvid` 合并历史并更新 `watched_at`。
- `DELETE /api/history` 清空全部历史；`DELETE /api/history/item?bvid=...` 删除单条。

### 2.7 `GET /api/img`

- 白名单域名校验；`w/h` 自动钳制到 64–1280；优先请求 B 站缩略图后缀（`@w_h_1c.jpg` 等），失败回退原图。
- 返回 `Content-Type: image/jpeg`、`Cache-Control: public, max-age=86400`。
- 非法地址返回 `400 { "error": "不支持的图片地址" }`；上游失败返回 `502`。

### 2.8 `GET /api/media`

- 白名单域名校验（`u`、`b` 中每个地址都要通过，非白名单地址被忽略；全部非法时返回 `400 { "error": "不支持的媒体地址" }`）；把浏览器请求的 `Range` 原样发给上游，透传 `206 Partial Content` 与 `Content-Range / Content-Length / Accept-Ranges / Content-Type / ETag / Last-Modified`，流式转发不落盘。
- 容错链：先试 `u`，失败再依次试 `b` 中的备用 CDN；全部失败且带 `bv` + `seg` 时调用后端按同一 `qn`（缺省 80）重新解析播放地址（`bvid` + `cid` + 分段序号 + `qn`）再试一次；仍失败返回首个错误。后台上游请求使用独立的媒体客户端（连接超时 10s、空闲读取超时 30s、无总超时）并携带 `Accept-Encoding: identity`。
- 上游未返回 `206` 时按 `200` 返回。`Cache-Control: no-store`。
- `qn` 参数沿用请求时的清晰度编号（16–127），直链过期重解析时不会把高清播放降回 80。

### 2.9 视频下载：`/api/downloads*`

**能力**：把 B 站视频保存到本地磁盘。由 `src/download.rs` 的 `DownloadManager` 管理，任务队列持久化在 `<data_dir>/downloads.json`（应用重启后仍在；启动时仍处于 queued/resolving/downloading/merging 的任务会被标记为 `error` 并提示中断，可点重试）。默认保存目录 `<data_dir>/downloads`（可在设置中用 `download_dir` 修改）。

**清晰度与取流**：`POST /api/downloads` 的 `quality` / `qn` 与 `/api/play` 用同一套写法；`auto` 会通过 `download_plan` 在当前登录态可得的视频流（durl 单文件或 DASH 视频流）里选清晰度最高的一档：
- **单文件直下**：`durl`（MP4）直接流式下载到 `<成片名>.part` 后改名为 `.mp4`；支持 `Range` 续传（取消或失败后重试会从已下载字节继续）。
- **DASH 音视频合流**：分别下载最佳视频流（按目标 `qn` 优先原档，缺失时降级到不高于目标的最高档）与最佳音频流（普通 AAC 优先，其次杜比/无损音轨），保存为 `.video.part` / `.audio.part`；随后调用 ffmpeg 合流：先 `-c copy -movflags +faststart` 无损封装，失败时回退为 `-c:v copy -c:a aac`（视频不重编码、音频转 AAC）。合流成功后才生成最终 `.mp4` 并清理临时文件。未检测到 ffmpeg 时，`needs_merge` 的档位不能下载（`downloadable=false`，`note` 注明需要 ffmpeg / 合流），单文件档位不受影响。
- 成片文件名：`{清理后的标题}-{bvid}-{qn短名}.mp4`（如 `标题-BV1xx-720P.mp4`），同名自动追加序号；标题与 BV/CID 为空时创建任务后由后端补全视频详情。

**`DownloadJob` 字段**

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | string | 任务 ID（`dl-…`） |
| `bvid` / `cid` | string / u64 | 视频标识（`cid=0` 时自动补全） |
| `title` / `author` / `cover` | string | 视频信息（缺省时自动从详情补全） |
| `dir` | string | 任务创建时选定的保存目录（重试时刷新为当前设置） |
| `qn` / `quality_label` | u32 / string | 实际下载的清晰度编号与展示名（如「高清 720P」「真彩 HDR」） |
| `status` | string | `queued` 排队 / `resolving` 解析地址 / `downloading` 下载中 / `merging` 合流中 / `done` 已完成 / `error` 失败 / `canceled` 已取消 |
| `phase` | string | 当前阶段中文说明（解析播放地址… / 下载视频流… / 下载音频流… / ffmpeg 合流中… / 已完成 / 已取消…） |
| `progress` | f64 | 总进度 0.0–1.0（单文件按字节；DASH 把视频流、音频流、合流阶段分别映射到 0–1；合流中为 0.97 左右） |
| `downloaded` / `total` | u64 | 已下载字节 / 总字节；完成后按磁盘上的成片文件大小回填（DASH 合流后显示的是最终 MP4 大小） |
| `speed` | u64 | 实时速度（字节/秒），完成、取消、失败时归零 |
| `file_name` / `file_path` | string | 成片文件名与绝对路径（完成后填充） |
| `error` / `note` | string | 失败原因 / 额外说明（如合流回退、试看提示） |
| `auto` / `needs_merge` | bool | 是否自动清晰度；是否走了 DASH 合流 |
| `hdr` / `dolby_vision` | bool | 该任务清晰度对应的 HDR / 杜比视界标记 |
| `created_at` / `updated_at` | u64 | Unix 时间戳（秒） |

**`DownloadsResponse`**：`{ items: DownloadJob[], dir: string, ffmpeg: bool, active: usize }`（`items` 按创建时间倒序，`dir` 为当前生效下载目录，`ffmpeg` 表示是否找到可用的 ffmpeg，`active` 为进行中任务数）。

**动作接口**：
- `POST /api/downloads/cancel` `{ "id": "..." }`：只能取消 queued/resolving/downloading/merging 的任务；取消后状态为 `canceled`，保留 `.part` 片段，`note` 说明保留片段可重试续传。
- `POST /api/downloads/retry` `{ "id": "..." }`：失败 / 取消的任务重置为 `queued` 并以当前下载目录重新排队，已完成的返回 400；进行中的返回 400。
- `POST /api/downloads/remove` `{ "id": "...", "delete_file": false }`：移除任务记录（进行中的返回 400）；`delete_file=true` 时同时删除该任务成片与临时片段（只允许删除位于任务 `dir`、当前下载目录或默认下载目录内的路径）。
- `POST /api/downloads/reveal` `{ "id": "..." }`（`id` 可省略）：在系统资源管理器中打开下载目录；带 `id` 且成片存在时定位并选中该文件。返回 `{ "ok": bool, "dir"?: string, "error"?: string }`（失败也返回 200，检查 `ok`）。

**实时进度**：任务状态变化时，后端通过 `/ws` 向所有连接广播：
```json
{ "type": "downloads", "items": [DownloadJob, ...], "dir": "D:\\...\\downloads", "ffmpeg": true, "active": 1 }
```
高频更新（下载循环每约 300ms 或状态切换时）节流广播；CPUI 原生壳另外通过内部 `UiEvent::Downloads` 通道刷新下载管理页。

---

### 2.10 实时混流与合流缓存：`GET /api/live/{name}`、`GET /api/merge/{id}` 与 `GET /api/merged/{name}`

由 `src/merge.rs` 的 `MergeManager` 管理，与下载队列相互独立：不写 `downloads.json`，不产生「下载管理」记录，只服务于放映厅播放。

- **任务生命周期（v1.5 实时混流）**：`/api/play?merge=1` 选中 DASH 计划时调用 `MergeManager::get_or_start_live`，以缓存键 `<bvid>-<cid>-<qn>-<md5(codecs/size/bandwidth/audio/duration) 前 10 位>` 去重（只允许字母数字与 `-_.`）。成片 `<id>.mp4` 已存在直接返回 `done`；进行中（`preparing` / `streaming` / `downloading` / `merging`）复用同一任务；否则创建 `<id>.live.part` 并在后台启动 ffmpeg：`-i <视频流代理> -i <音频流代理> -map 0:v:0 -map 1:a:0 -c copy -movflags frag_keyframe+empty_moov+default_base_moof -f mp4 pipe:1`，stdout 64KB 分块追加写入 `<id>.live.part`，stderr 收集末尾 2400 字符用于报错。每 150ms 更新进度（`status=streaming`，`progress = written / est * 0.94` 限制在 0.01–0.94，`est` 优先视频流+音频流 `size`，否则用 `total_hint`）。ffmpeg 退出成功后进入 `merging`，用 ffmpeg `-c copy -movflags +faststart -f mp4` 把 `live.part` remux 为 `<id>.final.part` 再 rename 为 `<id>.mp4`，`done` 后清理过期缓存；`live.part` 成功后延迟 45 秒删除，失败立即删除并置 `error`。启动时清理遗留 `*.part`（含 `*.live.part`）；缓存总大小默认上限 2 GiB（`BILISTAGE_MERGE_CACHE_MB`，单位 MiB），超出时按修改时间从最旧的成片开始淘汰（不删除进行中的任务文件）。
- **`GET /api/live/{name}`**：`name` 为 `<id>.mp4`（必须 `.mp4` 结尾且通过安全字符校验）。打开 `<data_dir>/merge/<id>.live.part`，以 `Body::from_stream(live_stream(...))` 流出：用 `tokio::fs::File` 读取，读到 EOF 且任务状态仍为 `preparing` / `streaming` / `downloading` 时每 30ms 轮询继续读取（尾随增长文件），状态为 `merging` / `done` / 未知时结束响应，任务 `error` 时向客户端返回流错误。响应头 `Content-Type: video/mp4`、`Accept-Ranges: none`、`Cache-Control: no-store`，chunked 无 `Content-Length`。缓冲不存在返回 404（`实时混流缓冲不存在或已转为本地缓存`）。前端用 MSE 将该响应逐块 append 到单 `SourceBuffer`（fMP4 自带 `moov` 与分段索引），因此可边下边播、可拖动并提前显示时长；不支持 MSE 时前端改为轮询 `/api/merge/{id}` 等待封装完成。v1.6.1 起 MSE 播放器按缓冲水位做 HTTP 背压（暂停读取时服务端 `live_stream` 的响应流随之暂停），已打开的 `.live.part` 文件句柄在 45 秒清理后仍可继续读到 EOF。
- **`GET /api/merge/{id}`**：返回 `MergeProgress`（结构见 2.4）；前端在收到 `PlayInfo.merge` 且需要等待封装时约每 600ms 轮询一次，完成后重新请求 `/api/play?...&merge=1` 拿到本地成片地址。未知或非法 `id` 返回 404。
- **`GET /api/merged/{name}`**：`name` 为 `<id>.mp4`（必须以 `.mp4` 结尾且通过安全字符校验，防止路径穿越）。返回封装后的本地成片文件，支持单段 `Range: bytes=start-end`（含 `bytes=start-` 开区间与越界截断），正常返回 `206 Partial Content`、`Content-Range: bytes start-end/total`、`Content-Length`、`Accept-Ranges: bytes`、`Content-Type: video/mp4`、`Cache-Control: no-store`；不带 `Range` 返回 `200`；`Range` 不可满足返回 `416` 并带 `Content-Range: bytes */total`。文件不存在返回 404。`<video>` 通过该接口拖动进度时由浏览器按需发起分段 Range 请求。

---

## 3. WebSocket 协议（`/ws`）

连接：`ws://127.0.0.1:{port}/ws`（纯文本 JSON 帧，无握手鉴权）。

**路由模型**

- **CPUI → 舞台**：CPUI 直接调用后端 `hub.send(json)`，Hub 把消息广播给所有 WS 连接。
- **舞台 → CPUI**：任意 WS 客户端发来的合法 JSON 帧都会作为 `UiEvent::Stage(Value)` 转给 CPUI 处理；CPUI 忽略不认识的类型。
- **独立网页版**：`?standalone=1` 不参与舞台握手（不发 `stage_ready`、不接收 CPUI 路由），但会额外建立一个轻量 WS 连接，只监听广播的 `downloads` 消息来刷新下载面板与下载管理页；其余数据仍走 REST。
- **连接边界通知**：Hub 维护客户端数量；`0 → 1` 时通知 CPUI `StageConnected`，`1 → 0` 时通知 `StageDisconnected`。多开独立网页版或调试探针短暂接入/断开不会把真实舞台误判为离线。

### 3.1 CPUI → 舞台

| `type` | 字段 | 说明 |
| --- | --- | --- |
| `settings` | `settings: { stage_quality?, stage_glow?, auto_rotate?, danmaku?, video_quality?, danmaku_opacity?, danmaku_scale?, danmaku_speed?, danmaku_density?, danmaku_area?, download_dir? }` | 更新舞台渲染画质/舞台炫光开关/自动旋转/视频清晰度/弹幕开关与弹幕外观设置/下载目录（字段可缺省，缺失字段保持不变）；`video_quality` 变化且舞台正在放映厅时，舞台会按当前进度重载当前视频；`download_dir` 用于下载弹层显示默认保存目录 |
| `route` | `route: "explore"`, `category?: string` | 切回星轨画廊；`category` 为分区 id（缺省用当前分区） |
| `open_video` | `bvid`, `video: VideoCard`, `resume?: number`, `autoplay?: bool` | 在放映厅打开视频；`resume` 为续播秒数，`autoplay` 默认 true |
| `command` | `action: "toggle_play"` | 在放映厅内切换播放/暂停；若舞台停留在探索模式但有 `currentCard`，则以 `resume` 重新进入放映厅 |
| `command` | `action: "pause"` | 暂停当前视频 |
| `command` | `action: "seek"`, `value: number` | 跳到第 `value` 秒（放映厅内 `cinema.seek`；探索模式有当前卡片时以该秒数进入且不自动播放） |
| `command` | `action: "set_favorite"`, `value: boolean` | 更新舞台当前视频的 ♥ 状态（由舞台持久化并回发 `favorite_changed`） |
| `layout` | `immersive: boolean` | 由 CPUI 主导的舞台布局切换：沉浸模式或真全屏时为 `true`（舞台窗口铺满主窗口客户区 / 整屏），退出二者后为 `false` |
| `fullscreen` | `on: boolean` | 由 CPUI 主导的真全屏状态同步（v1.3）：舞台据此切换画面内的「退出全屏」按钮与 `html.fs-shell` 样式；`stage_ready` 时 CPUI 也会补发一次当前状态 |

### 3.2 舞台 → CPUI

| `type` | 字段 | 说明 |
| --- | --- | --- |
| `stage_ready` | — | WebSocket 连上后立即发送，CPUI 据此推送初始 `settings` 与路由/视频并显示舞台窗口 |
| `stage_route` | `route: "watch"`, `video: VideoCard`, `resume: number`, `category: string` | 用户在舞台内进入放映厅（`sendRoute=true` 时）；CPUI 同步为「3D 放映厅」路由、标题与队列 |
| `stage_route` | `route: "explore"`, `category: string` | 用户在舞台内返回星轨画廊 |
| `playback` | `bvid`, `video?`, `playing`, `time`, `duration`, `quality`, `error`, `ended` | 播放状态回传；播放中约 380ms 节流，关键事件立即发送。`bvid` 变化表示自动连播切换 |
| `favorite_changed` | `bvid`, `favorited`, `video: VideoCard` | 舞台内点 ♥ 后发送；舞台自己已调用 `POST /api/favorites` 持久化 |
| `request_immersive` | `value: boolean` | 舞台右上角「沉浸 / 退出沉浸」按钮请求 CPUI 切换沉浸布局（CPUI 会回发 `layout`） |
| `request_fullscreen` | `value: boolean` | 舞台内按 `F` 或点全屏按钮请求 CPUI 切换真全屏（CPUI 回发 `fullscreen` 与 `layout`） |
| `toast` | `message`, `tone: "info" \| "error"` | 舞台提示消息（如自动播放被拦截、收藏保存失败、刷新失败沿用缓存） |
| `open_video_failed` | `bvid`, `error` | 打开或播放失败；CPUI 根据队列决定是否跳过 |

### 3.3 消息示例

```json
// CPUI → 舞台：打开视频并从第 30 秒续播
{"type":"open_video","bvid":"BV1ZfSszkEgj","video":{"bvid":"BV1ZfSszkEgj","title":"...","author":"...","duration":299},"resume":30,"autoplay":true}

// CPUI → 舞台：暂停 / 跳转 / 收藏 / 沉浸 / 真全屏
{"type":"command","action":"pause"}
{"type":"command","action":"seek","value":12.5}
{"type":"command","action":"set_favorite","value":true}
{"type":"layout","immersive":true}
{"type":"fullscreen","on":true}

// 舞台 → CPUI：播放状态、舞台侧路由变化与真全屏请求
{"type":"playback","bvid":"BV1ZfSszkEgj","playing":true,"time":8.8,"duration":299.5,"quality":"高清 720P","error":"","ended":false}
{"type":"stage_route","route":"watch","video":{"bvid":"BV1ZfSszkEgj"},"resume":0,"category":"popular"}
{"type":"favorite_changed","bvid":"BV1ZfSszkEgj","favorited":true,"video":{"bvid":"BV1ZfSszkEgj"}}
{"type":"request_fullscreen","value":true}

// 后端 → 所有连接（含独立网页版的轻量事件连接）：下载队列广播
{"type":"downloads","items":[DownloadJob],"dir":"D:\\...\\downloads","ffmpeg":true,"active":1}
```

> 说明：`stage_ready` 是舞台连接后的握手；独立网页版（`?standalone=1`）只建立用于接收 `downloads` 广播的轻量 WS，不发舞台消息。若自行用脚本连接 `/ws`，可收到 CPUI 广播的消息与 `downloads` 广播，发送的 JSON 也会被转给 CPUI（请只发送上述舞台侧类型，避免干扰界面状态）。