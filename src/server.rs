//! 本地 HTTP + WebSocket 服务：REST API、图片/媒体代理、静态资源内嵌与舞台通道。

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, LAST_MODIFIED,
    RANGE,
};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tower_http::cors::CorsLayer;

use crate::backend::{APP_VERSION, Backend, UiEvent};
use crate::bili::BiliError;
use crate::protocol::{
    DownloadJob, DownloadRequest, DownloadsResponse, FavoriteRequest, ProgressRequest,
    SettingsPatch, category_groups,
};
use crate::store::is_allowed_host;

include!(concat!(env!("OUT_DIR"), "/embedded_assets.rs"));

pub struct AppError {
    pub status: StatusCode,
    pub message: String,
}

impl AppError {
    pub fn bad(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
        }
    }
}

impl From<BiliError> for AppError {
    fn from(e: BiliError) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            message: e.to_string(),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

type ApiResult<T> = Result<Json<T>, AppError>;

fn router(backend: Arc<Backend>) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/categories", get(api_categories))
        .route("/api/feed", get(api_feed))
        .route("/api/search", get(api_search))
        .route("/api/video", get(api_video))
        .route("/api/play", get(api_play))
        .route("/api/related", get(api_related))
        .route("/api/comments", get(api_comments))
        .route("/api/state", get(api_state))
        .route("/api/settings", get(api_settings).post(api_settings_post))
        .route("/api/favorites", post(api_favorites))
        .route("/api/progress", post(api_progress))
        .route("/api/history", delete(api_history_clear))
        .route("/api/history/item", delete(api_history_remove))
        .route("/api/img", get(api_img))
        .route("/api/media", get(api_media))
        .route("/api/merge/{id}", get(api_merge_status))
        .route("/api/merged/{name}", get(api_merged))
        .route("/api/live/{name}", get(api_live))
        .route("/api/downloads", get(api_downloads).post(api_downloads_start))
        .route("/api/downloads/cancel", post(api_download_cancel))
        .route("/api/downloads/retry", post(api_download_retry))
        .route("/api/downloads/remove", post(api_download_remove))
        .route("/api/downloads/reveal", post(api_download_reveal))
        .route("/ws", get(ws_upgrade))
        .fallback(get(static_handler))
        .layer(CorsLayer::permissive())
        .with_state(backend)
}

/// 启动本地服务并返回实际监听地址。端口传 0 时由系统分配。
pub async fn serve(backend: Arc<Backend>, addr: &str) -> anyhow::Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    backend.set_port(local.port());
    let app = router(backend);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await;
    });
    Ok((local, handle))
}

// ---------------------------------------------------------------------------
// REST handlers
// ---------------------------------------------------------------------------

async fn health(State(b): State<Arc<Backend>>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "name": "BiliStage",
        "version": APP_VERSION,
        "port": b.port(),
        "stage_clients": b.hub.client_count(),
    }))
}

async fn api_categories() -> Json<Value> {
    Json(json!({ "groups": category_groups() }))
}

#[derive(Deserialize)]
struct FeedQuery {
    #[serde(default = "default_category")]
    category: String,
    #[serde(default)]
    refresh: bool,
}

fn default_category() -> String {
    "popular".into()
}

async fn api_feed(
    State(b): State<Arc<Backend>>,
    Query(q): Query<FeedQuery>,
) -> ApiResult<crate::protocol::FeedResponse> {
    Ok(Json(b.feed(&q.category, q.refresh).await?))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    #[serde(default = "one")]
    page: u32,
}

fn one() -> u32 {
    1
}

async fn api_search(
    State(b): State<Arc<Backend>>,
    Query(q): Query<SearchQuery>,
) -> ApiResult<crate::protocol::SearchResponse> {
    if q.q.trim().is_empty() {
        return Err(AppError::bad("搜索关键词不能为空"));
    }
    Ok(Json(b.search(&q.q, q.page).await?))
}

#[derive(Deserialize)]
struct BvidQuery {
    bvid: String,
}

async fn api_video(
    State(b): State<Arc<Backend>>,
    Query(q): Query<BvidQuery>,
) -> ApiResult<crate::protocol::VideoDetail> {
    if q.bvid.trim().is_empty() {
        return Err(AppError::bad("缺少 bvid"));
    }
    Ok(Json(b.video_detail(q.bvid.trim()).await?))
}

#[derive(Deserialize)]
struct PlayQuery {
    bvid: String,
    cid: Option<u64>,
    /// 清晰度偏好：auto / 1080 / 720 / 480 / 360（也接受 1080p 等写法）
    quality: Option<String>,
    /// 直接指定 B 站 qn（优先级高于 quality；16/32/64/80）
    qn: Option<u32>,
    /// `1` / `true`：允许高清档位走后端 DASH 合流播放（默认 0，保持旧调用行为）
    merge: Option<String>,
}

async fn api_play(
    State(b): State<Arc<Backend>>,
    Query(q): Query<PlayQuery>,
) -> ApiResult<crate::protocol::PlayInfo> {
    if q.bvid.trim().is_empty() {
        return Err(AppError::bad("缺少 bvid"));
    }
    let (effective_qn, auto) = if let Some(qn) = q.qn {
        (if qn == 0 { 80 } else { qn.min(127) }, qn == 0)
    } else {
        match q.quality.as_deref().map(str::trim) {
            None | Some("") | Some("auto") => (80, true),
            Some(raw) => match crate::protocol::parse_quality_pref(raw) {
                Some(v) => (v, false),
                None => return Err(AppError::bad("不支持的清晰度")),
            },
        }
    };
    let merge = matches!(
        q.merge.as_deref().map(str::trim),
        Some("1") | Some("true") | Some("yes")
    );
    Ok(Json(
        b.playback(q.bvid.trim(), q.cid, effective_qn, auto, merge).await?,
    ))
}

#[derive(Deserialize)]
struct RelatedQuery {
    bvid: String,
}

async fn api_related(
    State(b): State<Arc<Backend>>,
    Query(q): Query<RelatedQuery>,
) -> ApiResult<crate::protocol::RelatedResponse> {
    Ok(Json(b.related(&q.bvid).await?))
}

#[derive(Deserialize)]
struct CommentsQuery {
    aid: Option<u64>,
    bvid: Option<String>,
}

async fn api_comments(
    State(b): State<Arc<Backend>>,
    Query(q): Query<CommentsQuery>,
) -> ApiResult<crate::protocol::CommentsResponse> {
    let aid = match (q.aid, q.bvid) {
        (Some(a), _) if a != 0 => a,
        (_, Some(bv)) if !bv.is_empty() => b.video_detail(&bv).await?.video.aid,
        _ => return Err(AppError::bad("缺少 aid 或 bvid")),
    };
    Ok(Json(b.comments(aid).await?))
}

async fn api_state(State(b): State<Arc<Backend>>) -> Json<crate::protocol::StateSnapshot> {
    Json(b.state_snapshot().await)
}

async fn api_settings(State(b): State<Arc<Backend>>) -> Json<crate::protocol::PublicSettings> {
    Json(b.public_settings().await)
}

async fn api_settings_post(
    State(b): State<Arc<Backend>>,
    Json(patch): Json<SettingsPatch>,
) -> Json<crate::protocol::StateSnapshot> {
    let _ = b.patch_settings(patch).await;
    b.push_downloads(true).await;
    Json(b.state_snapshot().await)
}

// ---------------------------------------------------------------------------
// 本地视频下载
// ---------------------------------------------------------------------------

async fn api_downloads(State(b): State<Arc<Backend>>) -> Json<DownloadsResponse> {
    Json(b.downloads_snapshot().await)
}

async fn api_downloads_start(
    State(b): State<Arc<Backend>>,
    Json(req): Json<DownloadRequest>,
) -> ApiResult<DownloadJob> {
    let job = b.start_download(req).await.map_err(AppError::bad)?;
    Ok(Json(job))
}

#[derive(Deserialize)]
struct DownloadIdBody {
    id: String,
    #[serde(default)]
    delete_file: bool,
}

async fn api_download_cancel(
    State(b): State<Arc<Backend>>,
    Json(body): Json<DownloadIdBody>,
) -> ApiResult<DownloadsResponse> {
    if !b.cancel_download(body.id.trim()) {
        return Err(AppError::bad("任务不存在或已结束"));
    }
    b.push_downloads(true).await;
    Ok(Json(b.downloads_snapshot().await))
}

async fn api_download_retry(
    State(b): State<Arc<Backend>>,
    Json(body): Json<DownloadIdBody>,
) -> ApiResult<DownloadsResponse> {
    b.retry_download(body.id.trim()).await.map_err(AppError::bad)?;
    Ok(Json(b.downloads_snapshot().await))
}

async fn api_download_remove(
    State(b): State<Arc<Backend>>,
    Json(body): Json<DownloadIdBody>,
) -> ApiResult<DownloadsResponse> {
    b.remove_download(body.id.trim(), body.delete_file)
        .await
        .map_err(AppError::bad)?;
    b.push_downloads(true).await;
    Ok(Json(b.downloads_snapshot().await))
}

#[derive(Deserialize)]
struct RevealBody {
    #[serde(default)]
    id: Option<String>,
}

async fn api_download_reveal(
    State(b): State<Arc<Backend>>,
    Json(body): Json<RevealBody>,
) -> Json<Value> {
    match b.reveal_download(body.id.as_deref()).await {
        Ok(dir) => Json(json!({"ok": true, "dir": dir})),
        Err(e) => Json(json!({"ok": false, "error": e})),
    }
}

async fn api_favorites(
    State(b): State<Arc<Backend>>,
    Json(req): Json<FavoriteRequest>,
) -> Json<crate::protocol::StateSnapshot> {
    if req.video.bvid.trim().is_empty() {
        return Json(b.state_snapshot().await);
    }
    let _ = b.set_favorite(req.video, req.favorited).await;
    Json(b.state_snapshot().await)
}

async fn api_progress(
    State(b): State<Arc<Backend>>,
    Json(req): Json<ProgressRequest>,
) -> Json<Value> {
    let item = b
        .record_progress(req.video, req.bvid.trim(), req.progress, req.duration)
        .await;
    Json(json!({"ok": item.is_some()}))
}

async fn api_history_clear(State(b): State<Arc<Backend>>) -> Json<crate::protocol::StateSnapshot> {
    b.store.clear_history().await;
    Json(b.state_snapshot().await)
}

async fn api_history_remove(
    State(b): State<Arc<Backend>>,
    Query(q): Query<BvidQuery>,
) -> Json<crate::protocol::StateSnapshot> {
    b.store.remove_history(q.bvid.trim()).await;
    Json(b.state_snapshot().await)
}

#[derive(Deserialize)]
struct ImgQuery {
    u: String,
    #[serde(default = "img_w")]
    w: u32,
    #[serde(default = "img_h")]
    h: u32,
}

fn img_w() -> u32 {
    640
}
fn img_h() -> u32 {
    360
}

async fn api_img(State(b): State<Arc<Backend>>, Query(q): Query<ImgQuery>) -> Response {
    if !is_allowed_host(&q.u) {
        return AppError::bad("不支持的图片地址").into_response();
    }
    match b.image_bytes(&q.u, q.w, q.h).await {
        Ok(data) => Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "image/jpeg")
            .header(CACHE_CONTROL, "public, max-age=86400")
            .body(Body::from(data.as_ref().clone()))
            .unwrap(),
        Err(e) => AppError::from(e).into_response(),
    }
}

#[derive(Deserialize)]
struct MediaQuery {
    u: String,
    /// 备用 CDN 直链（`|` 分隔、各自 URL 编码）
    #[serde(default)]
    b: Option<String>,
    /// 原始稿件信息：直链过期（上游 403/404）时据此重新解析一次播放地址
    #[serde(default)]
    bv: Option<String>,
    #[serde(default)]
    cid: Option<u64>,
    #[serde(default)]
    seg: Option<usize>,
    /// 请求该直链时使用的清晰度 qn，刷新时沿用同一档位
    #[serde(default)]
    qn: Option<u32>,
}

/// 整理代理请求携带的候选直链（首选 + 备用 CDN），过滤非白名单地址并去重。
fn media_candidates(q: &MediaQuery) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |u: &str| {
        let u = u.trim();
        if !u.is_empty() && is_allowed_host(u) && !out.iter().any(|x| x == u) {
            out.push(u.to_string());
        }
    };
    push(&q.u);
    if let Some(b) = &q.b {
        for raw in b.split('|') {
            if let Ok(decoded) = urlencoding::decode(raw) {
                push(decoded.as_ref());
            }
        }
    }
    out
}

/// 依次尝试候选直链，返回第一个成功的上游响应。
async fn open_upstream(
    backend: &Arc<Backend>,
    candidates: &[String],
    range: Option<&str>,
) -> Result<reqwest::Response, BiliError> {
    let mut last_err: Option<BiliError> = None;
    for url in candidates {
        match backend
            .bili
            .upstream_get(url, "https://www.bilibili.com/", range)
            .await
        {
            Ok(resp) => return Ok(resp),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| BiliError::Api {
        code: 404,
        message: "没有可用的视频流地址".into(),
    }))
}

async fn api_media(
    State(b): State<Arc<Backend>>,
    headers: HeaderMap,
    Query(q): Query<MediaQuery>,
) -> Response {
    let candidates = media_candidates(&q);
    if candidates.is_empty() {
        return AppError::bad("不支持的媒体地址").into_response();
    }
    let range = headers
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let upstream = match open_upstream(&b, &candidates, range.as_deref()).await {
        Ok(r) => r,
        Err(first_err) => {
            // 直链签名过期时上游返回 403/404：用 bvid + cid + 分段序号重新解析播放地址再试一次
            let mut retry: Vec<String> = Vec::new();
            if let (Some(bv), Some(seg)) = (q.bv.as_deref(), q.seg) {
                if !bv.is_empty() {
                    let refresh_qn = q.qn.unwrap_or(80).clamp(16, 127);
                    if let Ok(fresh) = b
                        .refresh_media_sources(bv, q.cid.unwrap_or(0), seg, refresh_qn)
                        .await
                    {
                        for u in fresh {
                            if is_allowed_host(&u) && !candidates.contains(&u) && !retry.contains(&u) {
                                retry.push(u);
                            }
                        }
                    }
                }
            }
            if retry.is_empty() {
                return AppError::from(first_err).into_response();
            }
            match open_upstream(&b, &retry, range.as_deref()).await {
                Ok(r) => r,
                Err(_) => return AppError::from(first_err).into_response(),
            }
        }
    };
    let status = if upstream.status() == reqwest::StatusCode::PARTIAL_CONTENT {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let mut builder = Response::builder().status(status);
    for (src, dst) in [
        (CONTENT_TYPE, "content-type"),
        (CONTENT_LENGTH, "content-length"),
        (CONTENT_RANGE, "content-range"),
        (ACCEPT_RANGES, "accept-ranges"),
        (ETAG, "etag"),
        (LAST_MODIFIED, "last-modified"),
    ] {
        if let Some(v) = upstream.headers().get(&src).and_then(|x| x.to_str().ok()) {
            builder = builder.header(dst, v.to_string());
        }
    }
    if !upstream.headers().contains_key(ACCEPT_RANGES) {
        builder = builder.header("accept-ranges", "bytes");
    }
    builder = builder.header(CACHE_CONTROL, "no-store");
    let stream = upstream.bytes_stream().map(|r| {
        r.map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    });
    builder
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

// ---------------------------------------------------------------------------
// 合流播放：进度查询 + 本地合流成片（支持 Range，交给 <video> 播放/拖动）
// ---------------------------------------------------------------------------

/// 查询后台合流任务进度：`GET /api/merge/<id>`。成片已缓存时直接返回 `status=done`。
async fn api_merge_status(
    State(b): State<Arc<Backend>>,
    Path(id): Path<String>,
) -> ApiResult<crate::protocol::MergeProgress> {
    match b.merge.status(&id) {
        Some(p) => Ok(Json(p)),
        None => Err(AppError {
            status: StatusCode::NOT_FOUND,
            message: "合流任务不存在或已过期".into(),
        }),
    }
}

/// 解析单段 HTTP Range（`bytes=start-end` / `bytes=start-` / `bytes=-suffix`）。
/// `Ok(None)` 表示应忽略 Range 返回完整内容（未知单位或多段）；`Err(())` 表示范围不可满足（回 416）。
fn parse_http_range(raw: &str, len: u64) -> Result<Option<(u64, u64)>, ()> {
    if len == 0 {
        return Err(());
    }
    let Some(rest) = raw.trim().strip_prefix("bytes=") else {
        return Ok(None);
    };
    if rest.contains(',') {
        return Ok(None);
    }
    let Some((a, b)) = rest.split_once('-') else {
        return Err(());
    };
    let (a, b) = (a.trim(), b.trim());
    let (start, end) = if a.is_empty() {
        let suffix: u64 = b.parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        (len.saturating_sub(suffix), len - 1)
    } else {
        let start: u64 = a.parse().map_err(|_| ())?;
        if start >= len {
            return Err(());
        }
        let end = if b.is_empty() {
            len - 1
        } else {
            b.parse::<u64>().map_err(|_| ())?.min(len - 1)
        };
        if end < start {
            return Err(());
        }
        (start, end)
    };
    Ok(Some((start, end)))
}

/// 提供后台合流完成的本地 MP4：`GET /api/merged/<id>.mp4`，支持 Range / 206 以便拖动进度条与分段缓冲。
async fn api_merged(
    State(b): State<Arc<Backend>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let id = name.strip_suffix(".mp4").unwrap_or(&name);
    let Some(path) = b.merge.final_path(id) else {
        return AppError {
            status: StatusCode::NOT_FOUND,
            message: "合流缓存不存在或已被清理".into(),
        }
        .into_response();
    };
    let Ok(meta) = tokio::fs::metadata(&path).await else {
        return AppError {
            status: StatusCode::NOT_FOUND,
            message: "合流缓存不存在".into(),
        }
        .into_response();
    };
    let len = meta.len();
    if len == 0 {
        return AppError {
            status: StatusCode::NOT_FOUND,
            message: "合流缓存为空".into(),
        }
        .into_response();
    }
    let range_header = headers
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let range = match range_header.as_deref() {
        Some(raw) => match parse_http_range(raw, len) {
            Ok(r) => r,
            Err(()) => {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(CONTENT_RANGE, format!("bytes */{len}"))
                    .header(ACCEPT_RANGES, "bytes")
                    .body(Body::empty())
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
            }
        },
        None => None,
    };
    let (start, end) = range.unwrap_or((0, len - 1));
    let length = end - start + 1;
    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(_) => {
            return AppError {
                status: StatusCode::NOT_FOUND,
                message: "无法读取合流缓存".into(),
            }
            .into_response();
        }
    };
    if start > 0 {
        use tokio::io::AsyncSeekExt;
        if let Err(e) = file.seek(std::io::SeekFrom::Start(start)).await {
            return AppError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("读取合流缓存失败：{e}"),
            }
            .into_response();
        }
    }
    use tokio::io::AsyncReadExt;
    let stream = tokio_util::io::ReaderStream::new(file.take(length));
    let mut builder = Response::builder()
        .status(if range.is_some() {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(CONTENT_TYPE, "video/mp4")
        .header(ACCEPT_RANGES, "bytes")
        .header(CONTENT_LENGTH, length.to_string())
        .header(CACHE_CONTROL, "no-store");
    if let Some((s, e)) = range {
        builder = builder.header(CONTENT_RANGE, format!("bytes {s}-{e}/{len}"));
    }
    builder
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// 提供 DASH 实时混流中的 fMP4 流：`GET /api/live/<id>.mp4`，chunked 边下边播（前端用 MSE 追加播放）。
/// ffmpeg 仍在输出时持续跟随文件增长；任务进入封装/完成阶段后自然结束；任务失败时中断连接。
async fn api_live(
    State(b): State<Arc<Backend>>,
    Path(name): Path<String>,
) -> Response {
    let id = name.strip_suffix(".mp4").unwrap_or(&name);
    let Some(path) = b.merge.live_path(id) else {
        return AppError {
            status: StatusCode::NOT_FOUND,
            message: "实时混流缓冲不存在或已转为本地缓存".into(),
        }
        .into_response();
    };
    let file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(_) => {
            return AppError {
                status: StatusCode::NOT_FOUND,
                message: "无法读取实时混流缓冲".into(),
            }
            .into_response();
        }
    };
    let stream = crate::merge::live_stream(file, b.merge.clone(), id.to_string());
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "video/mp4")
        .header(ACCEPT_RANGES, "none")
        .header(CACHE_CONTROL, "no-store")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

// ---------------------------------------------------------------------------
// WebSocket
// ---------------------------------------------------------------------------

async fn ws_upgrade(ws: WebSocketUpgrade, State(b): State<Arc<Backend>>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, b))
}

async fn handle_socket(socket: WebSocket, backend: Arc<Backend>) {
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let (id, client_count) = backend.hub.register(tx.clone());

    // 发送欢迎消息
    let _ = tx.send(
        json!({
            "type": "server_hello",
            "version": APP_VERSION,
            "port": backend.port(),
        })
        .to_string(),
    );

    let send_task = tokio::spawn(async move {
        while let Some(text) = rx.recv().await {
            if sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    // 只在 0→1 的边界通知 UI：多开独立网页版或调试探针短暂连接/断开时，
    // 只要真实舞台仍然在线，就不能把 CPUI 的「舞台在线」状态翻成离线。
    if client_count == 1 {
        backend.notify_ui(UiEvent::StageConnected);
    }

    while let Some(Ok(msg)) = stream.next().await {
        match msg {
            Message::Text(text) => {
                let text_str: &str = text.as_ref();
                if let Ok(v) = serde_json::from_str::<Value>(text_str) {
                    backend.notify_ui(UiEvent::Stage(v));
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    let remaining = backend.hub.unregister(id);
    drop(tx);
    let _ = send_task.await;
    if remaining == 0 {
        backend.notify_ui(UiEvent::StageDisconnected);
    }
}

// ---------------------------------------------------------------------------
// 静态资源：开发期优先磁盘 web/dist，发布版优先内嵌
// ---------------------------------------------------------------------------

fn disk_dist_dir() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("BILISTAGE_WEB_DIST") {
        let dir = PathBuf::from(p);
        if dir.join("index.html").is_file() {
            return Some(dir);
        }
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web").join("dist");
    if dir.join("index.html").is_file() {
        Some(dir)
    } else {
        None
    }
}

fn safe_relative(path: &str) -> Option<String> {
    let cleaned = path.trim_start_matches('/');
    if cleaned.contains("..") || cleaned.contains('\\') {
        return None;
    }
    Some(cleaned.to_string())
}

fn cache_header(rel: &str) -> &'static str {
    if rel.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    }
}

fn embedded_lookup(rel: &str) -> Option<(&'static str, &'static str, &'static [u8])> {
    EMBEDDED_ASSETS
        .iter()
        .find(|(p, _, _)| *p == rel)
        .map(|(p, m, b)| (*p, *m, *b))
}

async fn static_handler(uri: Uri) -> Response {
    let Some(rel) = safe_relative(uri.path()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let rel = if rel.is_empty() { "index.html".to_string() } else { rel };

    let serve_disk = || -> Option<Response> {
        let dir = disk_dist_dir()?;
        // 发布版仅在显式设置 BILISTAGE_WEB_DIST 或 debug 构建时使用磁盘资源
        if !cfg!(debug_assertions) && std::env::var("BILISTAGE_WEB_DIST").is_err() {
            return None;
        }
        let mut path = dir.join(&rel);
        if !path.is_file() {
            path = dir.join("index.html");
        }
        let bytes = std::fs::read(&path).ok()?;
        let name = if path.ends_with("index.html") { "index.html" } else { rel.as_str() };
        let mime = embedded_lookup(name)
            .map(|(_, m, _)| m)
            .unwrap_or_else(|| guess_mime(name));
        Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, mime)
            .header(CACHE_CONTROL, cache_header(name))
            .body(Body::from(bytes))
            .ok()
    };

    if let Some(resp) = serve_disk() {
        return resp;
    }

    let (name, mime, bytes) = match embedded_lookup(&rel) {
        Some((p, m, b)) => (p, m, b),
        None => match embedded_lookup("index.html") {
            Some((p, m, b)) => (p, m, b),
            None => {
                return (
                    StatusCode::NOT_FOUND,
                    [(CONTENT_TYPE, "text/plain; charset=utf-8")],
                    "BiliStage 前端资源尚未构建：请先在 web/ 下执行 npm run build",
                )
                    .into_response();
            }
        },
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, mime)
        .header(CACHE_CONTROL, cache_header(name))
        .body(Body::from(bytes.to_vec()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn guess_mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_paths_reject_traversal() {
        assert_eq!(safe_relative("/assets/index.js").as_deref(), Some("assets/index.js"));
        assert!(safe_relative("/../secret").is_none());
        assert!(safe_relative("/a\\b").is_none());
        assert_eq!(safe_relative("/").as_deref(), Some(""));
    }

    #[test]
    fn cache_rules() {
        assert_eq!(cache_header("assets/a.js"), "public, max-age=31536000, immutable");
        assert_eq!(cache_header("index.html"), "no-cache");
    }

    #[test]
    fn http_range_parsing_for_merged_streams() {
        // 完整区间 / 开区间 / 后缀区间 / 越界截断
        assert_eq!(parse_http_range("bytes=0-99", 1000), Ok(Some((0, 99))));
        assert_eq!(parse_http_range("bytes=500-", 1000), Ok(Some((500, 999))));
        assert_eq!(parse_http_range("bytes=-200", 1000), Ok(Some((800, 999))));
        assert_eq!(parse_http_range("bytes=900-5000", 1000), Ok(Some((900, 999))));
        assert_eq!(parse_http_range("bytes=-5000", 1000), Ok(Some((0, 999))));
        // 不可满足：起点越界、后缀为 0、反向区间、非法数字
        assert_eq!(parse_http_range("bytes=1000-", 1000), Err(()));
        assert_eq!(parse_http_range("bytes=-0", 1000), Err(()));
        assert_eq!(parse_http_range("bytes=300-200", 1000), Err(()));
        assert_eq!(parse_http_range("bytes=abc-def", 1000), Err(()));
        assert_eq!(parse_http_range("bytes=0-", 0), Err(()));
        // 未知单位 / 多段 Range：忽略并返回完整内容
        assert_eq!(parse_http_range("items=0-10", 1000), Ok(None));
        assert_eq!(parse_http_range("bytes=0-10,20-30", 1000), Ok(None));
    }
}