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

`sessdata_set: bool`、`sessdata_tail: string`（SESSDATA 末 6 位）、`stage_quality: "high" | "balanced" | "low"`（3D 舞台渲染画质）、`auto_rotate: bool`、`danmaku: bool`、`volume: f64`（0–1）、`video_quality: "auto" | "1080" | "720" | "480" | "360"`（视频清晰度偏好）、`danmaku_opacity: f64`（0.3–1.0）、`danmaku_scale: f64`（0.7–1.6）、`danmaku_speed: f64`（0.5–2.0）、`danmaku_density: "sparse" | "normal" | "dense"`、`danmaku_area: "full" | "half"`（弹幕显示区域）。旧版 `state.json` 缺字段时自动用默认值补齐（`auto / 0.85 / 1.0 / 1.0 / normal / full`）。

### StateSnapshot

```json
{
  "favorites": [VideoCard],
  "history": [{ "video": VideoCard, "progress": 74.6, "duration": 299.5, "watched_at": 1798290000 }],
  "settings": PublicSettings,
  "account": { "logged_in": false, "uname": "", "mid": 0, "face": "", "level": 0 },
  "data_dir": "D:\\sgames\\bili-stage\\.runtime\\data",
  "version": "1.2.0"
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
| GET | `/api/play` | `bvid`、`cid`（可选，默认取详情中的 cid）、`quality`（可选：`auto/1080/720/480/360`，也接受 `1080p` 等写法）、`qn`（可选，直接指定 B 站 qn，优先于 `quality`） | `PlayInfo`（UGC 稿件失败或为空时自动识别 PGC `ep_id` 并改走番剧接口，见 2.4；非法 `quality` 返回 `400 不支持的清晰度`） |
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
| GET | `/api/media` | `u`（白名单视频 URL）、`b`（可选，备用 CDN 直链，`\|` 分隔且各自 URL 编码）、`bv` / `cid` / `seg`（可选，直链过期时用于重新解析）、`qn`（可选，重新解析时沿用同一清晰度，默认 80）、请求头 `Range` 可选 | MP4 流（200 / 206） |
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

清晰度参数：`quality` 支持 `auto`（默认，qn=80 让 B 站返回当前可得最高档）、`1080`（qn=80）、`720`（qn=64）、`480`（qn=32）、`360`（qn=16）；也可直接传 `qn=16/32/64/80`。`PlayInfo.quality` 与 `quality_label` 始终是**上游实际下发**的档位（例如匿名完整 PGC 剧集选 1080 也会被 B 站降为 360P），`accept_quality / accept_description` 给出当前稿件可选的档位列表，供前端生成清晰度菜单。DASH 兜底流会按期望 `qn` 选择不超过它的最高 AVC 档位（没有时取最接近的高档），并同步更新 `quality` 与标签。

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
  "logged_in": false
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
  "auto_rotate": true,
  "danmaku": true,
  "volume": 0.85,
  "video_quality": "auto",
  "danmaku_opacity": 0.85,
  "danmaku_scale": 1.0,
  "danmaku_speed": 1.0,
  "danmaku_density": "normal",
  "danmaku_area": "full"
}
```

  返回更新后的 `StateSnapshot`。`sessdata` 改变后会立即注入 B 站客户端。新字段在存储层统一归一化/钳制：`video_quality` 只认 `auto/1080/720/480/360`（`1080p` 等写法归一，非法值回落 `auto`）；`danmaku_opacity` 钳制到 0.3–1.0、`danmaku_scale` 0.7–1.6、`danmaku_speed` 0.5–2.0（`NaN`/非有限值回落默认）；`danmaku_density` 只认 `sparse/normal/dense`（其余回落 `normal`）；`danmaku_area` 只认 `full/half`（其余回落 `full`）。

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

---

## 3. WebSocket 协议（`/ws`）

连接：`ws://127.0.0.1:{port}/ws`（纯文本 JSON 帧，无握手鉴权）。

**路由模型**

- **CPUI → 舞台**：CPUI 直接调用后端 `hub.send(json)`，Hub 把消息广播给所有 WS 连接。
- **舞台 → CPUI**：任意 WS 客户端发来的合法 JSON 帧都会作为 `UiEvent::Stage(Value)` 转给 CPUI 处理；CPUI 忽略不认识的类型。
- **连接边界通知**：Hub 维护客户端数量；`0 → 1` 时通知 CPUI `StageConnected`，`1 → 0` 时通知 `StageDisconnected`。多开独立网页版或调试探针短暂接入/断开不会把真实舞台误判为离线。

### 3.1 CPUI → 舞台

| `type` | 字段 | 说明 |
| --- | --- | --- |
| `settings` | `settings: { stage_quality?, auto_rotate?, danmaku?, video_quality?, danmaku_opacity?, danmaku_scale?, danmaku_speed?, danmaku_density?, danmaku_area? }` | 更新舞台渲染画质/自动旋转/视频清晰度/弹幕开关与弹幕外观设置（字段可缺省，缺失字段保持不变）；`video_quality` 变化且舞台正在放映厅时，舞台会按当前进度重载当前视频 |
| `route` | `route: "explore"`, `category?: string` | 切回星轨画廊；`category` 为分区 id（缺省用当前分区） |
| `open_video` | `bvid`, `video: VideoCard`, `resume?: number`, `autoplay?: bool` | 在放映厅打开视频；`resume` 为续播秒数，`autoplay` 默认 true |
| `command` | `action: "toggle_play"` | 在放映厅内切换播放/暂停；若舞台停留在探索模式但有 `currentCard`，则以 `resume` 重新进入放映厅 |
| `command` | `action: "pause"` | 暂停当前视频 |
| `command` | `action: "seek"`, `value: number` | 跳到第 `value` 秒（放映厅内 `cinema.seek`；探索模式有当前卡片时以该秒数进入且不自动播放） |
| `command` | `action: "set_favorite"`, `value: boolean` | 更新舞台当前视频的 ♥ 状态（由舞台持久化并回发 `favorite_changed`） |
| `layout` | `immersive: boolean` | 由 CPUI 主导的沉浸布局切换（例如顶栏「沉浸 3D」按钮） |

### 3.2 舞台 → CPUI

| `type` | 字段 | 说明 |
| --- | --- | --- |
| `stage_ready` | — | WebSocket 连上后立即发送，CPUI 据此推送初始 `settings` 与路由/视频并显示舞台窗口 |
| `stage_route` | `route: "watch"`, `video: VideoCard`, `resume: number`, `category: string` | 用户在舞台内进入放映厅（`sendRoute=true` 时）；CPUI 同步为「3D 放映厅」路由、标题与队列 |
| `stage_route` | `route: "explore"`, `category: string` | 用户在舞台内返回星轨画廊 |
| `playback` | `bvid`, `video?`, `playing`, `time`, `duration`, `quality`, `error`, `ended` | 播放状态回传；播放中约 380ms 节流，关键事件立即发送。`bvid` 变化表示自动连播切换 |
| `favorite_changed` | `bvid`, `favorited`, `video: VideoCard` | 舞台内点 ♥ 后发送；舞台自己已调用 `POST /api/favorites` 持久化 |
| `request_immersive` | `value: boolean` | 舞台右上角「沉浸 / 退出沉浸」按钮请求 CPUI 切换沉浸布局（CPUI 会回发 `layout`） |
| `toast` | `message`, `tone: "info" \| "error"` | 舞台提示消息（如自动播放被拦截、收藏保存失败、刷新失败沿用缓存） |
| `open_video_failed` | `bvid`, `error` | 打开或播放失败；CPUI 根据队列决定是否跳过 |

### 3.3 消息示例

```json
// CPUI → 舞台：打开视频并从第 30 秒续播
{"type":"open_video","bvid":"BV1ZfSszkEgj","video":{"bvid":"BV1ZfSszkEgj","title":"...","author":"...","duration":299},"resume":30,"autoplay":true}

// CPUI → 舞台：暂停 / 跳转 / 收藏 / 沉浸
{"type":"command","action":"pause"}
{"type":"command","action":"seek","value":12.5}
{"type":"command","action":"set_favorite","value":true}
{"type":"layout","immersive":true}

// 舞台 → CPUI：播放状态与舞台侧路由变化
{"type":"playback","bvid":"BV1ZfSszkEgj","playing":true,"time":8.8,"duration":299.5,"quality":"高清 720P","error":"","ended":false}
{"type":"stage_route","route":"watch","video":{"bvid":"BV1ZfSszkEgj"},"resume":0,"category":"popular"}
{"type":"favorite_changed","bvid":"BV1ZfSszkEgj","favorited":true,"video":{"bvid":"BV1ZfSszkEgj"}}
```

> 说明：`stage_ready` 是舞台连接后的握手；独立网页版（`?standalone=1`）不建立 WebSocket，只走 REST。若自行用脚本连接 `/ws`，可收到 CPUI 广播的消息，发送的 JSON 也会被转给 CPUI（请只发送上述舞台侧类型，避免干扰界面状态）。