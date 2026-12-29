//! 应用后端门面：CPUI 原生界面与本地 HTTP/WS 服务共用同一份状态、缓存与 B 站客户端。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{RwLock, mpsc};

use crate::bili::{BiliClient, BiliError, DownloadKind, DownloadStream, thumb_url};
use crate::download::DownloadState;
use crate::merge::{MergeManager, merge_cache_key, mse_mime_for};
use crate::protocol::{
    AccountInfo, CommentsResponse, DownloadsResponse, FeedResponse, HistoryItem, LiveStreamInfo,
    PlayInfo, PublicSettings, RelatedResponse, SearchResponse, Settings, SettingsPatch,
    StateSnapshot, VideoCard, VideoDetail, category_info,
};
use crate::store::{ImageCache, Store, is_allowed_host};
use crate::util::now_ts;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub enum UiEvent {
    Stage(Value),
    StageConnected,
    StageDisconnected,
    Downloads(DownloadsResponse),
}

/// WebSocket 客户端 Hub：CPUI 通过它把命令发给 3D 舞台，舞台事件再回传给原生 UI。
#[derive(Default)]
pub struct Hub {
    inner: Mutex<HubInner>,
}

#[derive(Default)]
struct HubInner {
    next_id: u64,
    clients: HashMap<u64, mpsc::UnboundedSender<String>>,
}

impl Hub {
    /// 注册一个 WebSocket 客户端，返回 `(id, 注册后的在线客户端总数)`。
    /// 调用方可据此只在 0→1 / 1→0 的边界上通知原生界面，避免临时探针或独立网页版
    /// 的连接/断开把真实舞台的在线状态误置为离线。
    pub fn register(&self, tx: mpsc::UnboundedSender<String>) -> (u64, usize) {
        let mut inner = self.inner.lock().unwrap();
        inner.next_id += 1;
        let id = inner.next_id;
        inner.clients.insert(id, tx);
        (id, inner.clients.len())
    }

    /// 注销客户端，返回注销后仍在线的客户端总数。
    pub fn unregister(&self, id: u64) -> usize {
        if let Ok(mut inner) = self.inner.lock() {
            inner.clients.remove(&id);
            inner.clients.len()
        } else {
            0
        }
    }

    pub fn client_count(&self) -> usize {
        self.inner.lock().map(|i| i.clients.len()).unwrap_or(0)
    }

    /// 向所有舞台连接广播一条 JSON 消息，返回成功入队的连接数。
    pub fn send(&self, msg: &Value) -> usize {
        let text = msg.to_string();
        let inner = self.inner.lock().unwrap();
        let mut n = 0;
        for tx in inner.clients.values() {
            if tx.send(text.clone()).is_ok() {
                n += 1;
            }
        }
        n
    }
}

pub struct Backend {
    pub data_dir: PathBuf,
    port: AtomicU16,
    pub bili: BiliClient,
    pub store: Store,
    pub images: ImageCache,
    pub hub: Hub,
    pub downloads: DownloadState,
    pub merge: Arc<MergeManager>,
    feeds: RwLock<HashMap<String, CachedFeed>>,
    account_cache: RwLock<(AccountInfo, i64)>,
    ui_tx: Mutex<Option<mpsc::Sender<UiEvent>>>,
}

#[derive(Debug, Clone)]
struct CachedFeed {
    feed: FeedResponse,
    cached_at: i64,
}

const FEED_TTL_SECS: i64 = 180;

impl Backend {
    pub fn new(data_dir: PathBuf, port: u16) -> anyhow::Result<Arc<Self>> {
        std::fs::create_dir_all(&data_dir)?;
        let store = Store::load(&data_dir);
        let downloads = DownloadState::load(&data_dir);
        let merge = Arc::new(MergeManager::new(&data_dir));
        let bili = BiliClient::new()?;
        let backend = Arc::new(Self {
            data_dir,
            port: AtomicU16::new(port),
            bili,
            store,
            images: ImageCache::new(280),
            hub: Hub::default(),
            downloads,
            merge,
            feeds: RwLock::new(HashMap::new()),
            account_cache: RwLock::new((AccountInfo::default(), 0)),
            ui_tx: Mutex::new(None),
        });
        Ok(backend)
    }

    pub fn set_ui_sender(&self, tx: mpsc::Sender<UiEvent>) {
        *self.ui_tx.lock().unwrap() = Some(tx);
    }

    pub fn notify_ui(&self, event: UiEvent) {
        if let Some(tx) = self.ui_tx.lock().unwrap().clone() {
            let _ = tx.try_send(event);
        }
    }

    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }

    pub fn set_port(&self, port: u16) {
        self.port.store(port, Ordering::Relaxed);
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port())
    }

    pub fn data_dir_string(&self) -> String {
        self.data_dir.to_string_lossy().to_string()
    }

    /// 启动期初始化：把已保存的 SESSDATA 注入客户端，并后台预热匿名会话与账号状态。
    pub async fn warmup(self: &Arc<Self>) {
        let settings = self.store.settings().await;
        self.bili.set_sessdata(&settings.sessdata).await;
        let _ = self.bili.account().await;
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let _ = me.refresh_account().await;
            // 后台预热热门与排行缓存，进入发现页无需等待
            let _ = me.feed("popular", false).await;
            let _ = me.feed("all", false).await;
        });
    }

    // ------------------------------------------------------------------
    // 业务查询
    // ------------------------------------------------------------------

    pub async fn feed(self: &Arc<Self>, category: &str, force: bool) -> Result<FeedResponse, BiliError> {
        let info = category_info(category).unwrap_or_else(|| category_info("popular").unwrap());
        if !force {
            let cache = self.feeds.read().await;
            if let Some(c) = cache.get(info.id) {
                if now_ts() - c.cached_at < FEED_TTL_SECS || force {
                    return Ok(c.feed.clone());
                }
            }
        }
        let fetched = match info.kind {
            "popular" => self.bili.popular(1, 24).await,
            // 主分区优先走排行榜；番剧(13)/国创(167)/资讯(202) 等没有排行榜的分区
            // 先试分区近期热门（newlist_rank），不足一半再退回最新投稿（newlist）
            "ranking" => match self.bili.ranking(info.rid, 24).await {
                Ok(items) if !items.is_empty() => Ok(items),
                other => {
                    let mut fallback = self.bili.zone_rank(info.rid, 7, 24).await.unwrap_or_default();
                    if fallback.len() < 12 {
                        if let Ok(items) = self.bili.zone_newlist(info.rid, 1, 24).await {
                            if items.len() > fallback.len() {
                                fallback = items;
                            }
                        }
                    }
                    for c in &mut fallback {
                        if c.tname.is_empty() {
                            c.tname = info.label.to_string();
                        }
                        if c.tid == 0 {
                            c.tid = info.rid;
                        }
                    }
                    if fallback.is_empty() {
                        match other {
                            Err(e) => Err(e),
                            Ok(_) => Ok(fallback),
                        }
                    } else {
                        Ok(fallback)
                    }
                }
            },
            _ => self.bili.zone_feed(info.rid, info.group_rid, info.label, 24).await,
        };
        match fetched {
            Ok(items) => {
                let note = items.is_empty().then(|| "该分区暂时没有可展示的视频，换一个分区试试".to_string());
                let feed = FeedResponse {
                    category: info.id.to_string(),
                    kind: info.kind.to_string(),
                    label: info.label.to_string(),
                    blurb: info.blurb.clone(),
                    items,
                    fetched_at: now_ts(),
                    source: "bilibili".into(),
                    note,
                };
                // 空结果不缓存：B 站风控/限流可能只是瞬时为空，换分区或稍后重试即可恢复
                if !feed.items.is_empty() {
                    let mut cache = self.feeds.write().await;
                    cache.insert(
                        info.id.to_string(),
                        CachedFeed {
                            feed: feed.clone(),
                            cached_at: now_ts(),
                        },
                    );
                }
                Ok(feed)
            }
            Err(err) => {
                // 网络失败时退回上次缓存（即使已过期）
                if let Some(c) = self.feeds.read().await.get(info.id).cloned() {
                    let mut stale = c.feed;
                    stale.source = "cache".into();
                    stale.note = Some(format!("网络不可用，展示缓存内容（{}）", err));
                    return Ok(stale);
                }
                Err(err)
            }
        }
    }

    pub async fn search(&self, keyword: &str, page: u32) -> Result<SearchResponse, BiliError> {
        self.bili.search(keyword, page).await
    }

    pub async fn video_detail(&self, bvid: &str) -> Result<VideoDetail, BiliError> {
        self.bili.view(bvid).await
    }

    pub async fn related(&self, bvid: &str) -> Result<RelatedResponse, BiliError> {
        self.bili.related(bvid).await
    }

    pub async fn comments(&self, aid: u64) -> Result<CommentsResponse, BiliError> {
        self.bili.comments(aid).await
    }

    /// 获取播放信息，并把 B 站直链包装成本地代理地址，规避 Referer 校验与跨域限制。
    /// `qn` 为期望清晰度（16/32/64/80；0 视为 80 自动）。UGC 稿件切换 360P/720P 真实生效；
    /// 完整 PGC 剧集匿名只能拿到 360P，返回的 `quality/quality_label` 始终是上游实际下发的档位。
    /// 该入口不触发合流播放；需要播放 DASH 高档位时使用 [`Backend::playback`]。
    pub async fn playinfo(
        &self,
        bvid: &str,
        cid: Option<u64>,
        qn: u32,
    ) -> Result<PlayInfo, BiliError> {
        let qn = if qn == 0 { 80 } else { qn.min(127) };
        let cid = self.resolve_cid(bvid, cid).await?;
        let mut info = self.bili.playurl(bvid, cid, qn).await?;
        self.wrap_media_urls(&mut info, bvid, cid, qn);
        self.mark_merge_capability(&mut info, false);
        Ok(info)
    }

    async fn resolve_cid(&self, bvid: &str, cid: Option<u64>) -> Result<u64, BiliError> {
        match cid {
            Some(c) if c != 0 => Ok(c),
            _ => Ok(self.bili.view(bvid).await?.cid),
        }
    }

    /// 统一播放入口：`merge=true` 且本机检测到 ffmpeg 时，仅提供 DASH 分离音视频流的高清档位
    /// （480P 及以上、1080P60、4K、HDR 等）会启动后台 ffmpeg 实时混流：
    ///
    /// - 尚未缓存成片时返回 `live`（`/api/live/<id>.mp4` 的 MSE fMP4 地址与 MIME），前端边下边播秒开；
    ///   同时返回 `merge` 进度，供不支持 MSE 的编码回退为等待缓存完成；
    /// - ffmpeg 读完后自动封装为 `<data_dir>/merge/<id>.mp4` 缓存，之后 `urls` 直接指向 `/api/merged/<id>.mp4`；
    /// - 单文件更合适（如匿名「自动」选 720P 单文件）时与原播放链路完全一致；
    /// - `auto=true` 时会在单文件与 DASH 中选 qn 更高者，因此登录用户「自动」可直接实时混流播放最高档；
    /// - 未检测到 ffmpeg 时自动退回原单文件/无声兜底链路，清晰度目录仍如实标注需 ffmpeg。
    pub async fn playback(
        self: &Arc<Self>,
        bvid: &str,
        cid: Option<u64>,
        qn: u32,
        auto: bool,
        merge: bool,
    ) -> Result<PlayInfo, BiliError> {
        let qn = if qn == 0 { 80 } else { qn.min(127) };
        let cid = self.resolve_cid(bvid, cid).await?;
        let ffmpeg_ready = self.ffmpeg_path().is_some();
        let (mut info, plan) = if merge && ffmpeg_ready {
            let pb = self.bili.playback_plan(bvid, cid, qn, auto).await?;
            (pb.info, Some(pb.plan))
        } else {
            (self.bili.playurl(bvid, cid, qn).await?, None)
        };
        self.mark_merge_capability(&mut info, merge);

        if let Some(plan) = plan {
            if let DownloadKind::Dash { video, audio } = &plan.kind {
                let key = merge_cache_key(bvid, cid, plan.quality, video, audio, plan.duration);
                // 元数据先切到真实选中的合流档位，准备阶段前端即可显示目标清晰度
                info.quality = plan.quality;
                info.quality_label = plan.quality_label.clone();
                info.format = "mp4".into();
                info.hdr = plan.hdr;
                info.dolby_vision = plan.dolby_vision;
                if plan.duration > 0 {
                    info.duration = plan.duration;
                }
                let est_size = video.size.saturating_add(audio.size);
                if est_size > 0 {
                    info.size = est_size;
                }
                info.backups.clear();
                info.merged = false;
                info.merge = None;
                info.live = None;
                // ffmpeg 通过本地 /api/media 代理读取分离音视频流（代理内部自动处理 Referer、备用 CDN 与直链刷新）
                let live_mime = mse_mime_for(&video.codecs, &audio.codecs);
                let total_hint = if est_size > 0 { est_size } else { info.size };
                let video_proxy = self.wrap_stream_input(video, bvid, cid, plan.quality);
                let audio_proxy = self.wrap_stream_input(audio, bvid, cid, plan.quality);
                let progress = self.merge.get_or_start_live(
                    self,
                    key.clone(),
                    plan.quality,
                    plan.quality_label.clone(),
                    total_hint,
                    video_proxy,
                    audio_proxy,
                );
                if progress.status == "done" {
                    if progress.downloaded > 0 {
                        info.size = progress.downloaded;
                    }
                    let base = self.base_url();
                    info.urls = vec![format!(
                        "{base}/api/merged/{}.mp4",
                        urlencoding::encode(&key)
                    )];
                    info.segments = vec![info.duration as f64];
                    info.merged = true;
                    info.merge = None;
                } else {
                    info.urls.clear();
                    info.segments.clear();
                    let duration = if info.duration > 0 {
                        info.duration as f64
                    } else {
                        plan.duration as f64
                    };
                    if !live_mime.is_empty() {
                        info.live = Some(LiveStreamInfo {
                            id: key.clone(),
                            url: format!(
                                "{}/api/live/{}.mp4",
                                self.base_url(),
                                urlencoding::encode(&key)
                            ),
                            mime: live_mime,
                            duration,
                            quality: plan.quality,
                            quality_label: plan.quality_label.clone(),
                        });
                    }
                    info.merge = Some(progress);
                }
                return Ok(info);
            }
        }

        self.wrap_media_urls(&mut info, bvid, cid, qn);
        Ok(info)
    }

    /// 把 DASH 单路音/视频流包装成本地 `/api/media` 代理地址（含 `b=` 备用 CDN 参数），供 ffmpeg 实时混流读取。
    fn wrap_stream_input(
        &self,
        stream: &DownloadStream,
        bvid: &str,
        cid: u64,
        qn: u32,
    ) -> DownloadStream {
        let base = self.base_url();
        let bv_enc = urlencoding::encode(bvid).into_owned();
        let urls = match stream.urls.first() {
            Some(first) => {
                let mut url = format!(
                    "{base}/api/media?u={}&bv={bv_enc}&seg=0&qn={qn}",
                    urlencoding::encode(first)
                );
                if cid != 0 {
                    url.push_str(&format!("&cid={cid}"));
                }
                let backups: Vec<String> = stream
                    .urls
                    .iter()
                    .skip(1)
                    .map(|b| urlencoding::encode(b).into_owned())
                    .collect();
                if !backups.is_empty() {
                    url.push_str("&b=");
                    url.push_str(&backups.join("|"));
                }
                vec![url]
            }
            None => Vec::new(),
        };
        DownloadStream {
            urls,
            size: stream.size,
            bandwidth: stream.bandwidth,
            codecs: stream.codecs.clone(),
        }
    }

    /// 把 B 站直链包装成本地 `/api/media` 代理地址，并清空仅供内部重试使用的备用直链。
    fn wrap_media_urls(&self, info: &mut PlayInfo, bvid: &str, cid: u64, qn: u32) {
        let base = self.base_url();
        let bv_enc = urlencoding::encode(bvid).into_owned();
        let mut wrapped = Vec::with_capacity(info.urls.len());
        for (i, raw) in info.urls.iter().enumerate() {
            // 带上 bvid/cid/分段序号/清晰度：直链过期（403/404）时 /api/media 可按同一清晰度重新解析一次
            let mut url = format!(
                "{base}/api/media?u={}&bv={bv_enc}&seg={i}&qn={qn}",
                urlencoding::encode(raw)
            );
            if cid != 0 {
                url.push_str(&format!("&cid={cid}"));
            }
            if let Some(bs) = info.backups.get(i) {
                let encoded: Vec<String> = bs
                    .iter()
                    .map(|b| urlencoding::encode(b).into_owned())
                    .collect();
                if !encoded.is_empty() {
                    url.push_str("&b=");
                    url.push_str(&encoded.join("|"));
                }
            }
            wrapped.push(url);
        }
        info.urls = wrapped;
        info.backups.clear();
    }

    /// 将清晰度目录中的 DASH 合流能力与本机 ffmpeg 可用性合并：
    /// - `merge_enabled=true` 且检测到 ffmpeg：可合流档位标为可播并提示「合流播放」；
    /// - `merge_enabled=true` 但没有 ffmpeg：保持不可播（若原本是无声 DASH 兜底则保留可播并说明）；
    /// - `merge_enabled=false`（旧链路调用）：不把合流档位标为可播，仅说明需要 `merge=1`。
    fn mark_merge_capability(&self, info: &mut PlayInfo, merge_enabled: bool) {
        let ffmpeg_ready = self.ffmpeg_path().is_some();
        for q in &mut info.qualities {
            if !q.merge_playable {
                continue;
            }
            if !merge_enabled {
                if ffmpeg_ready {
                    q.note = "需合流播放（/api/play?merge=1）".into();
                } else if q.playable {
                    q.note = "当前为无声兜底流；安装 ffmpeg 可合流播放".into();
                } else {
                    q.note = "需安装 ffmpeg 才能合流播放（仍可下载）".into();
                }
            } else if ffmpeg_ready {
                q.playable = true;
                q.note = "实时混流播放（边下边混，首次自动缓存）".into();
            } else if q.playable {
                q.note = "当前为无声兜底流；安装 ffmpeg 可合流播放".into();
            } else {
                q.note = "需安装 ffmpeg 才能合流播放（仍可下载）".into();
            }
        }
    }

    /// 重新解析指定分段的直链（首选 + 备用 CDN），供 `/api/media` 在上游返回 403/404 时重试。
    pub async fn refresh_media_sources(
        &self,
        bvid: &str,
        cid: u64,
        seg: usize,
        qn: u32,
    ) -> Result<Vec<String>, BiliError> {
        let cid = if cid != 0 {
            cid
        } else {
            self.bili.view(bvid).await?.cid
        };
        let info = self.bili.playurl(bvid, cid, qn).await?;
        let idx = if seg < info.urls.len() { seg } else { 0 };
        let mut out = Vec::new();
        if let Some(u) = info.urls.get(idx) {
            out.push(u.clone());
        }
        if let Some(bs) = info.backups.get(idx) {
            out.extend(bs.iter().cloned());
        }
        Ok(out)
    }

    pub async fn account(&self) -> AccountInfo {
        let (acc, at) = self.account_cache.read().await.clone();
        if at != 0 && now_ts() - at < 60 {
            return acc;
        }
        self.refresh_account().await.unwrap_or(acc)
    }

    pub async fn refresh_account(&self) -> Result<AccountInfo, BiliError> {
        let acc = self.bili.account().await?;
        *self.account_cache.write().await = (acc.clone(), now_ts());
        Ok(acc)
    }

    pub async fn state_snapshot(&self) -> StateSnapshot {
        let account = self.account().await;
        self.store.state_snapshot(account, APP_VERSION).await
    }

    pub async fn public_settings(&self) -> PublicSettings {
        PublicSettings::from(&self.store.settings().await)
    }

    /// 更新设置；如果 SESSDATA 改变，立即同步客户端并刷新账号与账号缓存。
    pub async fn patch_settings(&self, patch: SettingsPatch) -> Settings {
        let sess_changed = patch.sessdata.is_some();
        let settings = self.store.patch_settings(patch).await;
        if sess_changed {
            self.bili.set_sessdata(&settings.sessdata).await;
            let _ = self.refresh_account().await;
        }
        settings
    }

    pub async fn set_favorite(&self, video: VideoCard, favorited: bool) -> bool {
        let res = self.store.set_favorite(video, favorited).await;
        res
    }

    pub async fn record_progress(
        &self,
        video: Option<VideoCard>,
        bvid: &str,
        progress: f64,
        duration: f64,
    ) -> Option<HistoryItem> {
        self.store.record_progress(video, bvid, progress, duration).await
    }

    // ------------------------------------------------------------------
    // 图片缓存（供 CPUI 原生封面与网页 /api/img 共用）
    // ------------------------------------------------------------------

    pub async fn image_bytes(
        &self,
        pic: &str,
        w: u32,
        h: u32,
    ) -> Result<std::sync::Arc<Vec<u8>>, BiliError> {
        if !is_allowed_host(pic) {
            return Err(BiliError::Api {
                code: 400,
                message: "不支持的图片地址".into(),
            });
        }
        let w = w.clamp(64, 1280);
        let h = h.clamp(64, 1280);
        let key = format!("{w}x{h}:{pic}");
        if let Some(hit) = self.images.get(&key) {
            return Ok(hit);
        }
        let resized = thumb_url(pic, w, h);
        let resp = match self
            .bili
            .upstream_get(&resized, "https://www.bilibili.com/", None)
            .await
        {
            Ok(r) => r,
            Err(_) => {
                // 某些图床不支持缩放后缀，退回原图
                self.bili
                    .upstream_get(pic, "https://www.bilibili.com/", None)
                    .await?
            }
        };
        let bytes = resp.bytes().await.map_err(|e| BiliError::Network(e.to_string()))?;
        let data = std::sync::Arc::new(bytes.to_vec());
        self.images.put(key, data.clone());
        Ok(data)
    }
}

/// 让舞台连接已建立后，CPUI 能通过 hub 发送初始同步消息。
pub async fn broadcast_stage(backend: &Backend, msg: Value) -> usize {
    backend.hub.send(&msg)
}

/// 组装舞台连接欢迎消息（仅用于测试/调试）。
pub fn hello_payload() -> Value {
    json!({"type": "server_hello", "version": APP_VERSION})
}

/// 长时间没有舞台连接时的提示文案。
pub fn stage_offline_hint() -> &'static str {
    "3D 舞台尚未连接，可点击「重连舞台」或在浏览器中打开 3D 网页版"
}

/// 确保全局 tokio 运行时不会阻塞：给非 async 上下文提供便捷入口。
pub fn spawn_detached<F>(fut: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(fut);
    }
}

/// 轮询等待（仅用于测试/诊断）。
pub async fn sleep_secs(secs: f64) {
    tokio::time::sleep(Duration::from_secs_f64(secs)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hub_register_unregister_reports_connection_boundaries() {
        let hub = Hub::default();
        let (tx1, _rx1) = mpsc::unbounded_channel::<String>();
        let (tx2, _rx2) = mpsc::unbounded_channel::<String>();
        let (id1, n1) = hub.register(tx1);
        assert_eq!(n1, 1, "首个连接：0→1，应通知 StageConnected");
        let (id2, n2) = hub.register(tx2);
        assert_eq!(n2, 2, "第二个连接（探针/独立网页版）不改变在线边界");
        assert_eq!(hub.unregister(id2), 1, "探针断开后仍有真实舞台在线");
        assert_eq!(hub.unregister(id1), 0, "最后一个连接断开：1→0，应通知 StageDisconnected");
        assert_eq!(hub.client_count(), 0);
    }

    #[test]
    fn hub_broadcast_reaches_all_clients() {
        let hub = Hub::default();
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let (_id, _) = hub.register(tx);
        let n = hub.send(&json!({"type": "command", "action": "pause"}));
        assert_eq!(n, 1);
        let text = rx.try_recv().unwrap();
        assert!(text.contains("\"action\":\"pause\""));
    }
}