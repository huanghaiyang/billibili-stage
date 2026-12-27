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

`sessdata_set: bool`、`sessdata_tail: string`（SESSDATA 末 6 位）、`stage_quality: "high" | "balanced" | "low"`、`auto_rotate: bool`、`danmaku: bool`、`volume: f64`（0–1）。

### StateSnapshot

```json
{
  "favorites": [VideoCard],
  "history": [{ "video": VideoCard, "progress": 74.6, "duration": 299.5, "watched_at": 1798290000 }],
  "settings": PublicSettings,
  "account": { "logged_in": false, "uname": "", "mid": 0, "face": "", "level": 0 },
  "data_dir": "D:\\sgames\\bili-stage\\.runtime\\data",
  "version": "1.0.0"
}
```

---

## 2. REST API

| 方法 | 路径 | 查询 / 请求体 | 返回 |
| --- | --- | --- | --- |
| GET | `/api/health` | — | `{ ok: true, name: "BiliStage", version, port, stage_clients }` |
| GET | `/api/feed` | `category`（默认 `popular`）、`refresh`（`true/false`，默认 false） | `FeedResponse` |
| GET | `/api/search` | `q`（必填）、`page`（默认 1） | `SearchResponse` |
| GET | `/api/video` | `bvid` | `VideoDetail` |
| GET | `/api/play` | `bvid`、`cid`（可选，默认取详情中的 cid） | `PlayInfo` |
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
| GET | `/api/media` | `u`（白名单视频 URL）、请求头 `Range` 可选 | MP4 流（200 / 206） |
| GET | `/ws` | — | WebSocket 升级（见第 3 节） |
| GET | 其他任意路径 | — | 前端静态资源（找不到回退 `index.html`） |

### 2.1 `GET /api/feed`

- `category`：`popular`（热门，B 站 `/x/web-interface/popular`，请求最多 24 条）或排行榜分区 id：`all`、`animation`、`music`、`game`、`knowledge`、`digital`、`film`、`food`（B 站 `ranking/v2`，请求最多 24 条；实际条数以上游返回与过滤结果为准）。
- 服务端缓存 180 秒；`refresh=true` 强制重新拉取。网络失败时返回上次缓存并把 `source` 改为 `"cache"`、`note` 标明原因。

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

`urls` 已重写为本地代理地址（`http://127.0.0.1:{port}/api/media?u=...`），可直接交给 `<video>` 播放；`segments` 为每段时长（秒）。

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
{ "sessdata": "可选，传空字符串清除", "stage_quality": "high", "auto_rotate": true, "danmaku": true, "volume": 0.85 }
```

  返回更新后的 `StateSnapshot`。`sessdata` 改变后会立即注入 B 站客户端。

- `POST /api/favorites`：`favorited=false` 表示取消收藏；`video.bvid` 为空时直接返回当前快照。
- `POST /api/progress`：`progress` 小于 0.5 秒的记录由调用方过滤；服务端按 `bvid` 合并历史并更新 `watched_at`。
- `DELETE /api/history` 清空全部历史；`DELETE /api/history/item?bvid=...` 删除单条。

### 2.7 `GET /api/img`

- 白名单域名校验；`w/h` 自动钳制到 64–1280；优先请求 B 站缩略图后缀（`@w_h_1c.jpg` 等），失败回退原图。
- 返回 `Content-Type: image/jpeg`、`Cache-Control: public, max-age=86400`。
- 非法地址返回 `400 { "error": "不支持的图片地址" }`；上游失败返回 `502`。

### 2.8 `GET /api/media`

- 白名单域名校验；把浏览器请求的 `Range` 原样发给上游，透传 `206 Partial Content` 与 `Content-Range / Content-Length / Accept-Ranges / Content-Type / ETag / Last-Modified`，流式转发不落盘。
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
| `settings` | `settings: { stage_quality?, auto_rotate?, danmaku? }` | 更新舞台画质/自动旋转/弹幕开关（字段可缺省，缺失字段保持不变） |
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