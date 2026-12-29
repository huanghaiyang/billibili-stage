//! CPUI 原生客户端的状态、消息循环与舞台联动逻辑。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpui::{Bitmap, Waker};
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::backend::Backend;
use crate::protocol::{
    AccountInfo, DownloadRequest, DownloadsResponse, FeedResponse, HistoryItem, SearchResponse,
    SettingsPatch, StateSnapshot, VideoCard, category_info,
};
use crate::stage::{StageController, open_in_browser};
use crate::util::now_ts;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route {
    Explore,
    Watch,
    Search,
    Favorites,
    History,
    Downloads,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToastTone {
    Info,
    Success,
    Error,
}

pub struct NowPlaying {
    pub video: VideoCard,
    pub playing: bool,
    pub time: f64,
    pub duration: f64,
    pub quality: String,
    pub stage_error: Option<String>,
}

pub enum Msg {
    Feed {
        category: String,
        result: Result<FeedResponse, String>,
    },
    Search {
        keyword: String,
        result: Result<SearchResponse, String>,
    },
    Snapshot(StateSnapshot),
    Account(AccountInfo),
    FavoritesRefreshed(Vec<VideoCard>),
    HistoryRefreshed(Vec<HistoryItem>),
    Downloads(DownloadsResponse),
    Stage(Value),
    StageConnected,
    StageDisconnected,
    Cover {
        key: String,
        bitmap: Arc<Bitmap>,
    },
    CoverFailed {
        key: String,
    },
    Toast(String, ToastTone),
}

pub struct BiliApp {
    pub backend: Arc<Backend>,
    pub rt: Handle,
    pub stage: StageController,
    pub tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
    pub waker_slot: Arc<Mutex<Option<Waker>>>,

    // 路由与导航
    pub route: Route,
    pub nav_sel: Route,
    pub category: String,
    pub cat_sel: String,
    /// 侧栏当前展开二级分区列表的主分区 rid。
    pub zone_expanded: Option<u32>,
    pub immersive: bool,
    /// 原生窗口真全屏（CPUI `ui.set_fullscreen`）。
    pub fullscreen: bool,
    /// 下一帧 CPUI 绘制前需要应用的全屏状态。
    pub pending_fullscreen: Option<bool>,

    // 下载
    pub downloads: DownloadsResponse,
    pub pref_download_dir: String,
    pub dl_dir_input: String,
    pub confirm_delete_dl: Option<String>,

    // 舞台连接
    pub stage_connected: bool,
    pub stage_ready: bool,
    pub pending_open: Option<(String, f64)>,

    // 内容
    pub feeds: HashMap<String, FeedResponse>,
    pub feed_loading: bool,
    pub feed_error: Option<String>,
    pub search_input: String,
    pub search_keyword: String,
    pub search_page: u32,
    pub search_resp: Option<SearchResponse>,
    pub search_loading: bool,
    pub search_error: Option<String>,
    pub favorites: Vec<VideoCard>,
    pub history: Vec<HistoryItem>,
    pub account: AccountInfo,

    // 设置镜像
    pub pref_quality: String,
    pub pref_stage_glow: bool,
    pub pref_auto_rotate: bool,
    pub pref_danmaku: bool,
    pub pref_video_quality: String,
    pub pref_danmaku_opacity: f64,
    pub pref_danmaku_scale: f64,
    pub pref_danmaku_speed: f64,
    pub pref_danmaku_density: String,
    pub pref_danmaku_area: String,
    pub sessdata_input: String,
    pub sessdata_set: bool,
    pub sessdata_tail: String,
    pub data_dir: String,

    // 播放
    pub now_playing: Option<NowPlaying>,
    pub queue: Vec<VideoCard>,
    pub queue_idx: usize,
    pub queue_origin: String,

    // 封面与提示
    pub covers: HashMap<String, Arc<Bitmap>>,
    pub covers_pending: HashSet<String>,
    pub toast_queue: VecDeque<(String, ToastTone)>,
    pub confirm_clear_history: bool,
    pub confirm_clear_favorites: bool,
    pub started: bool,
    pub last_history_refresh: Instant,
}

fn wake_slot(slot: &Arc<Mutex<Option<Waker>>>) {
    let waker = slot.lock().ok().and_then(|g| g.clone());
    if let Some(w) = waker {
        w.wake();
    }
}

pub fn ellipsis(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

impl BiliApp {
    pub fn new(
        backend: Arc<Backend>,
        rt: Handle,
        port: u16,
        tx: Sender<Msg>,
        rx: Receiver<Msg>,
        waker_slot: Arc<Mutex<Option<Waker>>>,
    ) -> Self {
        let persisted = rt.block_on(backend.store.snapshot());
        let data_dir = backend.data_dir_string();
        let stage = StageController::new(port, backend.data_dir.clone());
        let pref_quality = persisted.settings.stage_quality.clone();
        let pref_stage_glow = persisted.settings.stage_glow;
        let pref_auto_rotate = persisted.settings.auto_rotate;
        let pref_danmaku = persisted.settings.danmaku;
        let pref_video_quality = persisted.settings.video_quality.clone();
        let pref_danmaku_opacity = persisted.settings.danmaku_opacity;
        let pref_danmaku_scale = persisted.settings.danmaku_scale;
        let pref_danmaku_speed = persisted.settings.danmaku_speed;
        let pref_danmaku_density = persisted.settings.danmaku_density.clone();
        let pref_danmaku_area = persisted.settings.danmaku_area.clone();
        let pref_download_dir = persisted.settings.download_dir.clone();
        let sess = persisted.settings.sessdata.trim();
        let sessdata_set = !sess.is_empty();
        let sessdata_tail = if sess.len() > 6 {
            sess[sess.len() - 6..].to_string()
        } else {
            String::new()
        };
        let mut app = Self {
            backend,
            rt,
            stage,
            tx,
            rx,
            waker_slot,
            route: Route::Explore,
            nav_sel: Route::Explore,
            category: "popular".into(),
            cat_sel: "popular".into(),
            // 默认展开「动画」组，进入客户端就能看到二级分区入口
            zone_expanded: Some(1),
            immersive: false,
            fullscreen: false,
            pending_fullscreen: None,
            downloads: DownloadsResponse::default(),
            dl_dir_input: pref_download_dir.clone(),
            pref_download_dir,
            confirm_delete_dl: None,
            stage_connected: false,
            stage_ready: false,
            pending_open: None,
            feeds: HashMap::new(),
            feed_loading: false,
            feed_error: None,
            search_input: String::new(),
            search_keyword: String::new(),
            search_page: 1,
            search_resp: None,
            search_loading: false,
            search_error: None,
            favorites: persisted.favorites,
            history: persisted.history,
            account: AccountInfo::default(),
            pref_quality,
            pref_stage_glow,
            pref_auto_rotate,
            pref_danmaku,
            pref_video_quality,
            pref_danmaku_opacity,
            pref_danmaku_scale,
            pref_danmaku_speed,
            pref_danmaku_density,
            pref_danmaku_area,
            sessdata_input: String::new(),
            sessdata_set,
            sessdata_tail,
            data_dir,
            now_playing: None,
            queue: Vec::new(),
            queue_idx: 0,
            queue_origin: "feed".into(),
            covers: HashMap::new(),
            covers_pending: HashSet::new(),
            toast_queue: VecDeque::new(),
            confirm_clear_history: false,
            confirm_clear_favorites: false,
            started: false,
            last_history_refresh: Instant::now() - Duration::from_secs(60),
        };
        app.apply_start_route_env();
        app
    }

    /// 可选启动深链（主要用于 QA / 截图 / 快速直达某个原生页面）：
    /// `BILISTAGE_START_CATEGORY=<category id>` 直接进入指定主分区或二级分区（如 `sub-24`、`sports`），
    /// `BILISTAGE_START_ROUTE=explore|watch|search|favorites|history|downloads|settings`，
    /// 配合 `BILISTAGE_START_QUERY=<关键词>` 可在启动时直接停在搜索结果页。
    fn apply_start_route_env(&mut self) {
        if let Ok(cat) = std::env::var("BILISTAGE_START_CATEGORY") {
            if let Some(info) = category_info(cat.trim()) {
                self.category = info.id.to_string();
                self.cat_sel = info.id.to_string();
                if info.group_rid != 0 {
                    self.zone_expanded = Some(info.group_rid);
                }
                self.route = Route::Explore;
                self.nav_sel = Route::Explore;
            }
        }
        let Ok(raw) = std::env::var("BILISTAGE_START_ROUTE") else {
            return;
        };
        match raw.trim().to_ascii_lowercase().as_str() {
            "search" => {
                self.route = Route::Search;
                self.nav_sel = Route::Search;
                let kw = std::env::var("BILISTAGE_START_QUERY")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "原神".to_string());
                self.search_keyword = kw.clone();
                self.search_input = kw;
                self.search_page = 1;
            }
            "favorites" => {
                self.route = Route::Favorites;
                self.nav_sel = Route::Favorites;
            }
            "history" => {
                self.route = Route::History;
                self.nav_sel = Route::History;
            }
            "settings" => {
                self.route = Route::Settings;
                self.nav_sel = Route::Settings;
            }
            "downloads" => {
                self.route = Route::Downloads;
                self.nav_sel = Route::Downloads;
            }
            "watch" => {
                self.route = Route::Watch;
                self.nav_sel = Route::Watch;
            }
            _ => {}
        }
    }

    pub fn push_toast(&mut self, text: impl Into<String>, tone: ToastTone) {
        self.toast_queue.push_back((text.into(), tone));
    }

    fn spawn_task<F>(&self, fut: F)
    where
        F: std::future::Future<Output = Msg> + Send + 'static,
    {
        let tx = self.tx.clone();
        let slot = self.waker_slot.clone();
        self.rt.spawn(async move {
            let msg = fut.await;
            let _ = tx.send(msg);
            wake_slot(&slot);
        });
    }

    pub fn is_favorite(&self, bvid: &str) -> bool {
        self.favorites.iter().any(|v| v.bvid == bvid)
    }

    /// 启动后的一次性任务：拉取状态、账号信息、当前分区内容。
    pub fn after_start(&mut self) {
        self.spawn_snapshot();
        let backend = Arc::clone(&self.backend);
        self.spawn_task(async move {
            match backend.refresh_account().await {
                Ok(acc) => Msg::Account(acc),
                Err(_) => Msg::Account(AccountInfo::default()),
            }
        });
        let category = self.category.clone();
        self.load_feed(&category, false);
        self.refresh_downloads();
        if self.route == Route::Search && !self.search_keyword.is_empty() {
            let kw = self.search_keyword.clone();
            self.run_search(kw, 1);
        }
    }

    pub fn drain_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            self.handle_msg(msg);
        }
    }

    fn handle_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Feed { category, result } => {
                self.feed_loading = false;
                match result {
                    Ok(feed) => {
                        let items = feed.items.clone();
                        self.feeds.insert(category.clone(), feed);
                        if category == self.category {
                            self.feed_error = None;
                            if self.queue_origin == "feed" {
                                self.queue = items;
                                if let Some(np) = &self.now_playing {
                                    if let Some(pos) = self.queue.iter().position(|v| v.bvid == np.video.bvid) {
                                        self.queue_idx = pos;
                                    }
                                }
                                if self.queue_idx >= self.queue.len() {
                                    self.queue_idx = 0;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        if category == self.category {
                            self.feed_error = Some(e);
                        }
                    }
                }
            }
            Msg::Search { keyword, result } => {
                self.search_loading = false;
                if keyword != self.search_keyword {
                    return;
                }
                match result {
                    Ok(resp) => {
                        self.search_error = None;
                        self.search_resp = Some(resp);
                    }
                    Err(e) => {
                        self.search_error = Some(e);
                    }
                }
            }
            Msg::Snapshot(snap) => self.apply_snapshot(snap),
            Msg::Account(acc) => {
                self.account = acc;
            }
            Msg::FavoritesRefreshed(favs) => {
                self.favorites = favs;
            }
            Msg::HistoryRefreshed(hist) => {
                self.history = hist;
                self.last_history_refresh = Instant::now();
            }
            Msg::Downloads(resp) => {
                self.downloads = resp;
            }
            Msg::Stage(v) => self.handle_stage_event(v),
            Msg::StageConnected => {
                self.stage_connected = true;
                self.stage.connected = true;
            }
            Msg::StageDisconnected => {
                self.stage_connected = false;
                self.stage_ready = false;
                self.pending_open = None;
                self.stage.connected = false;
                if let Some(np) = &mut self.now_playing {
                    np.playing = false;
                }
                if self.immersive {
                    self.set_immersive(false);
                }
                if self.fullscreen {
                    self.fullscreen = false;
                    self.pending_fullscreen = Some(false);
                    self.stage.write_layout(false);
                }
                self.confirm_delete_dl = None;
                self.sync_stage_visibility();
            }
            Msg::Cover { key, bitmap } => {
                self.covers_pending.remove(&key);
                self.covers.insert(key, bitmap);
            }
            Msg::CoverFailed { key } => {
                self.covers_pending.remove(&key);
            }
            Msg::Toast(text, tone) => self.push_toast(text, tone),
        }
    }

    pub fn apply_snapshot(&mut self, snap: StateSnapshot) {
        self.favorites = snap.favorites;
        self.history = snap.history;
        self.account = snap.account;
        self.pref_quality = snap.settings.stage_quality;
        self.pref_stage_glow = snap.settings.stage_glow;
        self.pref_auto_rotate = snap.settings.auto_rotate;
        self.pref_danmaku = snap.settings.danmaku;
        self.pref_video_quality = snap.settings.video_quality;
        self.pref_danmaku_opacity = snap.settings.danmaku_opacity;
        self.pref_danmaku_scale = snap.settings.danmaku_scale;
        self.pref_danmaku_speed = snap.settings.danmaku_speed;
        self.pref_danmaku_density = snap.settings.danmaku_density;
        self.pref_danmaku_area = snap.settings.danmaku_area;
        self.pref_download_dir = snap.settings.download_dir;
        if self.dl_dir_input.trim() != self.pref_download_dir.trim() {
            self.dl_dir_input = self.pref_download_dir.clone();
        }
        self.sessdata_set = snap.settings.sessdata_set;
        self.sessdata_tail = snap.settings.sessdata_tail;
        if !snap.data_dir.is_empty() {
            self.data_dir = snap.data_dir;
        }
        self.sync_settings_to_stage();
    }

    pub fn spawn_snapshot(&self) {
        let backend = Arc::clone(&self.backend);
        self.spawn_task(async move { Msg::Snapshot(backend.state_snapshot().await) });
    }

    pub fn apply_settings(&self, patch: SettingsPatch) {
        let backend = Arc::clone(&self.backend);
        self.spawn_task(async move {
            let _ = backend.patch_settings(patch).await;
            Msg::Snapshot(backend.state_snapshot().await)
        });
    }

    pub fn sync_settings_to_stage(&self) {
        if self.stage_ready {
            self.backend.hub.send(&json!({
                "type": "settings",
                "settings": {
                    "stage_quality": self.pref_quality,
                    "stage_glow": self.pref_stage_glow,
                    "auto_rotate": self.pref_auto_rotate,
                    "danmaku": self.pref_danmaku,
                    "video_quality": self.pref_video_quality,
                    "danmaku_opacity": self.pref_danmaku_opacity,
                    "danmaku_scale": self.pref_danmaku_scale,
                    "danmaku_speed": self.pref_danmaku_speed,
                    "danmaku_density": self.pref_danmaku_density,
                    "danmaku_area": self.pref_danmaku_area,
                    "download_dir": self.pref_download_dir,
                }
            }));
        }
        if self.stage_ready {
            self.backend
                .hub
                .send(&json!({"type": "fullscreen", "on": self.fullscreen}));
        }
    }

    // ------------------------------------------------------------------
    // 封面懒加载
    // ------------------------------------------------------------------

    pub fn ensure_cover(&mut self, pic: &str, w: u32, h: u32) -> Option<Arc<Bitmap>> {
        if pic.trim().is_empty() {
            return None;
        }
        let key = format!("{w}x{h}|{pic}");
        if let Some(bm) = self.covers.get(&key) {
            return Some(bm.clone());
        }
        if self.covers_pending.contains(&key) || self.covers.len() > 420 {
            return None;
        }
        self.covers_pending.insert(key.clone());
        let backend = Arc::clone(&self.backend);
        let tx = self.tx.clone();
        let slot = self.waker_slot.clone();
        let pic = pic.to_string();
        let key2 = key.clone();
        self.rt.spawn(async move {
            let msg = match backend.image_bytes(&pic, w, h).await {
                Ok(bytes) => match Bitmap::from_jpeg(&bytes) {
                    Ok(bm) => Msg::Cover {
                        key: key2,
                        bitmap: Arc::new(bm),
                    },
                    Err(_) => Msg::CoverFailed { key: key2 },
                },
                Err(_) => Msg::CoverFailed { key: key2 },
            };
            let _ = tx.send(msg);
            wake_slot(&slot);
        });
        None
    }

    // ------------------------------------------------------------------
    // 内容加载与搜索
    // ------------------------------------------------------------------

    pub fn load_feed(&mut self, category: &str, force: bool) {
        if !force {
            if let Some(feed) = self.feeds.get(category).cloned() {
                if now_ts() - feed.fetched_at < 180 && feed.source == "bilibili" {
                    if category == self.category && self.queue_origin == "feed" {
                        self.queue = feed.items.clone();
                        self.queue_idx = self.queue_idx.min(self.queue.len().saturating_sub(1));
                    }
                    return;
                }
            }
        }
        self.feed_loading = true;
        self.feed_error = None;
        let backend = Arc::clone(&self.backend);
        let cat = category.to_string();
        self.spawn_task(async move {
            let result = backend.feed(&cat, force).await.map_err(|e| e.to_string());
            Msg::Feed {
                category: cat,
                result,
            }
        });
    }

    pub fn submit_search(&mut self) {
        let keyword = self.search_input.trim().to_string();
        if keyword.is_empty() {
            self.push_toast("请输入搜索关键词", ToastTone::Info);
            return;
        }
        self.search_keyword = keyword.clone();
        self.search_page = 1;
        self.search_loading = true;
        self.search_error = None;
        self.route = Route::Search;
        self.nav_sel = Route::Search;
        self.exit_immersive();
        self.pause_for_hidden_stage();
        self.run_search(keyword, 1);
        self.sync_stage_visibility();
    }

    pub fn run_search(&mut self, keyword: String, page: u32) {
        self.search_loading = true;
        self.search_error = None;
        let backend = Arc::clone(&self.backend);
        self.spawn_task(async move {
            let result = backend.search(&keyword, page).await.map_err(|e| e.to_string());
            Msg::Search { keyword, result }
        });
    }

    pub fn retry_search(&mut self) {
        if !self.search_keyword.is_empty() {
            let kw = self.search_keyword.clone();
            let page = self.search_page;
            self.run_search(kw, page);
        }
    }

    pub fn search_page(&mut self, page: u32) {
        if self.search_keyword.is_empty() || self.search_loading || page == 0 {
            return;
        }
        self.search_page = page;
        let kw = self.search_keyword.clone();
        self.run_search(kw, page);
    }

    // ------------------------------------------------------------------
    // 导航
    // ------------------------------------------------------------------

    pub fn exit_immersive(&mut self) {
        if self.fullscreen {
            self.set_fullscreen(false);
        }
        if self.immersive {
            self.set_immersive(false);
        }
    }

    fn pause_for_hidden_stage(&mut self) {
        if matches!(
            self.route,
            Route::Search | Route::Favorites | Route::History | Route::Downloads | Route::Settings
        ) {
            if let Some(np) = &mut self.now_playing {
                if np.playing {
                    np.playing = false;
                    self.backend.hub.send(&json!({"type": "command", "action": "pause"}));
                }
            }
        }
    }

    pub fn sync_stage_visibility(&mut self) {
        let want = matches!(self.route, Route::Explore | Route::Watch) && self.stage_ready;
        self.stage.set_visible(want);
    }

    pub fn navigate(&mut self, target: Route) {
        match target {
            Route::Explore => self.go_explore(),
            Route::Watch => self.go_watch_current(),
            Route::Search => {
                self.route = Route::Search;
                self.nav_sel = Route::Search;
                self.exit_immersive();
                self.pause_for_hidden_stage();
                if self.search_resp.is_none() && !self.search_keyword.is_empty() {
                    let kw = self.search_keyword.clone();
                    let page = self.search_page;
                    self.run_search(kw, page);
                }
                self.sync_stage_visibility();
            }
            Route::Favorites => {
                self.route = Route::Favorites;
                self.nav_sel = Route::Favorites;
                self.exit_immersive();
                self.pause_for_hidden_stage();
                self.spawn_snapshot();
                self.sync_stage_visibility();
            }
            Route::History => {
                self.route = Route::History;
                self.nav_sel = Route::History;
                self.exit_immersive();
                self.pause_for_hidden_stage();
                self.confirm_clear_history = false;
                self.spawn_snapshot();
                self.sync_stage_visibility();
            }
            Route::Downloads => {
                self.route = Route::Downloads;
                self.nav_sel = Route::Downloads;
                self.exit_immersive();
                self.pause_for_hidden_stage();
                self.confirm_delete_dl = None;
                self.refresh_downloads();
                self.sync_stage_visibility();
            }
            Route::Settings => {
                self.route = Route::Settings;
                self.nav_sel = Route::Settings;
                self.exit_immersive();
                self.pause_for_hidden_stage();
                self.spawn_snapshot();
                self.sync_stage_visibility();
            }
        }
    }

    pub fn go_explore(&mut self) {
        self.route = Route::Explore;
        self.nav_sel = Route::Explore;
        if let Some(np) = &mut self.now_playing {
            np.playing = false;
        }
        let cat = self.category.clone();
        self.queue_origin = "feed".into();
        self.load_feed(&cat, false);
        self.send_route_explore();
        self.sync_stage_visibility();
    }

    pub fn send_route_explore(&self) {
        if self.stage_ready {
            self.backend.hub.send(&json!({
                "type": "route",
                "route": "explore",
                "category": self.category,
            }));
        }
    }

    pub fn select_category(&mut self, id: &str) {
        let Some(info) = category_info(id) else {
            self.cat_sel = self.category.clone();
            return;
        };
        if matches!(
            self.route,
            Route::Search | Route::Favorites | Route::History | Route::Downloads | Route::Settings
        ) {
            self.exit_immersive();
            self.pause_for_hidden_stage();
        }
        self.category = info.id.to_string();
        self.cat_sel = info.id.to_string();
        // 自动展开当前分类所在的主分区（主分区本身 / 二级分区的父分区）
        if info.group_rid != 0 {
            self.zone_expanded = Some(info.group_rid);
        }
        self.route = Route::Explore;
        self.nav_sel = Route::Explore;
        self.queue_origin = "feed".into();
        if let Some(np) = &mut self.now_playing {
            np.playing = false;
        }
        self.load_feed(info.id, false);
        self.send_route_explore();
        self.sync_stage_visibility();
    }

    pub fn go_watch_current(&mut self) {
        let Some(np) = &self.now_playing else {
            self.nav_sel = self.route;
            self.push_toast("还没有播放中的视频，先去 3D 星轨画廊挑一张卡片吧", ToastTone::Info);
            return;
        };
        let card = np.video.clone();
        let resume = np.time;
        self.route = Route::Watch;
        self.nav_sel = Route::Watch;
        self.start_watch(card, resume, true);
    }

    pub fn set_immersive(&mut self, on: bool) {
        let allowed = matches!(self.route, Route::Explore | Route::Watch) && self.stage_ready;
        let on = on && allowed;
        if self.immersive == on {
            return;
        }
        self.immersive = on;
        self.apply_stage_layout();
    }

    /// 写入舞台布局文件并通知舞台：真全屏或沉浸模式都把舞台铺满客户区。
    fn apply_stage_layout(&mut self) {
        let zero = self.immersive || self.fullscreen;
        self.stage.write_layout(zero);
        if self.stage_ready {
            self.backend.hub.send(&json!({"type": "layout", "immersive": zero}));
        }
    }

    fn send_layout_flag(&self) {
        if self.stage_ready {
            self.backend.hub.send(&json!({"type": "layout", "immersive": true}));
        }
    }

    /// 真全屏开关：CPUI 原生窗口无边框全屏 + 3D 舞台铺满整屏。
    pub fn set_fullscreen(&mut self, on: bool) {
        let allowed = matches!(self.route, Route::Explore | Route::Watch) && self.stage_ready;
        let on = on && allowed;
        if self.fullscreen == on {
            return;
        }
        self.fullscreen = on;
        self.pending_fullscreen = Some(on);
        self.apply_stage_layout();
        if self.stage_ready {
            self.backend.hub.send(&json!({"type": "fullscreen", "on": on}));
        }
    }

    pub fn toggle_fullscreen(&mut self) {
        self.set_fullscreen(!self.fullscreen);
    }

    // ------------------------------------------------------------------
    // 下载：同步状态、创建任务与任务操作
    // ------------------------------------------------------------------

    /// 在后台 runtime 里执行下载相关异步任务并把结果 Msg 回灌给 UI。
    fn spawn_dl_task<F>(&self, fut: F)
    where
        F: std::future::Future<Output = Vec<Msg>> + Send + 'static,
    {
        let tx = self.tx.clone();
        let slot = self.waker_slot.clone();
        self.rt.spawn(async move {
            for msg in fut.await {
                let _ = tx.send(msg);
            }
            wake_slot(&slot);
        });
    }

    pub fn refresh_downloads(&self) {
        let backend = Arc::clone(&self.backend);
        self.spawn_dl_task(async move {
            let resp = backend.downloads_snapshot().await;
            vec![Msg::Downloads(resp)]
        });
    }

    pub fn start_download_current(&mut self) {
        let Some(np) = &self.now_playing else {
            self.push_toast("还没有正在播放的视频，无法创建下载任务", ToastTone::Info);
            return;
        };
        let bvid = np.video.bvid.clone();
        if bvid.is_empty() {
            return;
        }
        let req = DownloadRequest {
            bvid,
            cid: 0,
            title: np.video.title.clone(),
            author: np.video.author.clone(),
            cover: np.video.pic.clone(),
            quality: Some(self.pref_video_quality.clone()),
            qn: None,
        };
        let backend = Arc::clone(&self.backend);
        let quality_label = self.pref_video_quality.clone();
        self.spawn_dl_task(async move {
            let _ = backend.clone().push_downloads(true).await;
            let mut out = Vec::new();
            match backend.start_download(req).await {
                Ok(job) => {
                    let resp = backend.downloads_snapshot().await;
                    out.push(Msg::Downloads(resp));
                    let q = if quality_label.eq_ignore_ascii_case("auto") {
                        "自动".to_string()
                    } else {
                        quality_label
                    };
                    out.push(Msg::Toast(
                        format!("已加入下载队列：{}（{q}）", ellipsis(&job.title, 22)),
                        ToastTone::Success,
                    ));
                }
                Err(e) => {
                    out.push(Msg::Toast(
                        format!("创建下载任务失败：{e}"),
                        ToastTone::Error,
                    ));
                }
            }
            out
        });
    }

    pub fn cancel_download_id(&mut self, id: &str) {
        let backend = Arc::clone(&self.backend);
        if !self.backend.cancel_download(id) {
            self.push_toast("任务已不在进行中", ToastTone::Info);
        }
        self.spawn_dl_task(async move {
            backend.push_downloads(true).await;
            vec![Msg::Downloads(backend.downloads_snapshot().await)]
        });
    }

    pub fn retry_download_id(&mut self, id: &str) {
        let backend = Arc::clone(&self.backend);
        let id = id.to_string();
        self.spawn_dl_task(async move {
            let mut out = Vec::new();
            match backend.clone().retry_download(&id).await {
                Ok(job) => {
                    let resp = backend.downloads_snapshot().await;
                    out.push(Msg::Downloads(resp));
                    out.push(Msg::Toast(
                        format!("已重新开始下载：{}", ellipsis(&job.title, 22)),
                        ToastTone::Success,
                    ));
                }
                Err(e) => {
                    out.push(Msg::Toast(format!("重试失败：{e}"), ToastTone::Error));
                }
            }
            out
        });
    }

    pub fn remove_download_id(&mut self, id: &str, delete_file: bool) {
        let backend = Arc::clone(&self.backend);
        let id = id.to_string();
        self.spawn_dl_task(async move {
            let mut out = Vec::new();
            match backend.remove_download(&id, delete_file).await {
                Ok(()) => {
                    let resp = backend.downloads_snapshot().await;
                    out.push(Msg::Downloads(resp));
                    out.push(Msg::Toast(
                        if delete_file {
                            "已删除本地文件与记录".to_string()
                        } else {
                            "已移除下载记录".to_string()
                        },
                        ToastTone::Success,
                    ));
                }
                Err(e) => {
                    out.push(Msg::Toast(format!("删除失败：{e}"), ToastTone::Error));
                }
            }
            out
        });
    }

    pub fn reveal_download_id(&mut self, id: Option<&str>) {
        let backend = Arc::clone(&self.backend);
        let id = id.map(|s| s.to_string());
        self.spawn_dl_task(async move {
            match backend.reveal_download(id.as_deref()).await {
                Ok(_) => Vec::new(),
                Err(e) => vec![Msg::Toast(format!("无法打开下载位置：{e}"), ToastTone::Error)],
            }
        });
    }

    // ------------------------------------------------------------------
    // 播放与队列
    // ------------------------------------------------------------------

    pub fn start_watch(&mut self, card: VideoCard, resume: f64, notify_stage: bool) {
        if card.bvid.is_empty() {
            return;
        }
        if let Some(pos) = self.queue.iter().position(|v| v.bvid == card.bvid) {
            self.queue_idx = pos;
        } else if self.queue.is_empty() {
            self.queue = vec![card.clone()];
            self.queue_idx = 0;
            self.queue_origin = "stage".into();
        }
        let duration = card.duration as f64;
        self.route = Route::Watch;
        self.nav_sel = Route::Watch;
        self.now_playing = Some(NowPlaying {
            video: card,
            playing: false,
            time: resume.max(0.0),
            duration: duration.max(0.0),
            quality: "正在接入 3D 放映厅…".into(),
            stage_error: None,
        });
        if notify_stage {
            self.send_open_or_pending();
        }
        self.sync_stage_visibility();
    }

    pub fn open_from_list(
        &mut self,
        list: Vec<VideoCard>,
        idx: usize,
        origin: &str,
        resume: Option<f64>,
    ) {
        if idx >= list.len() {
            return;
        }
        self.queue = list;
        self.queue_idx = idx;
        self.queue_origin = origin.to_string();
        let card = self.queue[idx].clone();
        self.start_watch(card, resume.unwrap_or(0.0), true);
    }

    pub fn send_open_or_pending(&mut self) {
        let Some(np) = &self.now_playing else {
            return;
        };
        let bvid = np.video.bvid.clone();
        let resume = np.time;
        if self.stage_ready {
            let video = np.video.clone();
            self.pending_open = None;
            self.backend.hub.send(&json!({
                "type": "open_video",
                "bvid": bvid,
                "resume": resume,
                "video": video,
                "autoplay": true,
            }));
        } else {
            self.pending_open = Some((bvid, resume));
        }
    }

    pub fn toggle_play(&mut self) {
        let Some(np) = &self.now_playing else {
            return;
        };
        if !self.stage_ready {
            self.push_toast("3D 放映厅尚未就绪，请稍候…", ToastTone::Info);
            return;
        }
        let _ = np;
        self.backend
            .hub
            .send(&json!({"type": "command", "action": "toggle_play"}));
    }

    pub fn prev_video(&mut self) {
        let Some(np) = &self.now_playing else {
            return;
        };
        if np.time > 3.0 || self.queue.len() <= 1 {
            self.backend
                .hub
                .send(&json!({"type": "command", "action": "seek", "value": 0.0}));
            if let Some(np) = &mut self.now_playing {
                np.time = 0.0;
            }
            return;
        }
        let idx = if self.queue_idx == 0 {
            self.queue.len() - 1
        } else {
            self.queue_idx - 1
        };
        let list = self.queue.clone();
        let origin = self.queue_origin.clone();
        self.open_from_list(list, idx, &origin, None);
    }

    pub fn next_video(&mut self) {
        if self.now_playing.is_none() {
            return;
        }
        if self.queue.len() <= 1 {
            self.push_toast("播放队列里只有一个视频", ToastTone::Info);
            return;
        }
        let idx = (self.queue_idx + 1) % self.queue.len();
        let list = self.queue.clone();
        let origin = self.queue_origin.clone();
        self.open_from_list(list, idx, &origin, None);
    }

    pub fn toggle_favorite_current(&mut self) {
        let Some(np) = &self.now_playing else {
            return;
        };
        let video = np.video.clone();
        let favorited = !self.is_favorite(&video.bvid);
        if favorited {
            self.favorites.retain(|v| v.bvid != video.bvid);
            self.favorites.insert(0, video.clone());
            self.favorites.truncate(200);
            self.push_toast(format!("已收藏：{}", ellipsis(&video.title, 26)), ToastTone::Success);
        } else {
            self.favorites.retain(|v| v.bvid != video.bvid);
            self.push_toast("已取消收藏", ToastTone::Info);
        }
        let backend = Arc::clone(&self.backend);
        let video2 = video.clone();
        self.spawn_task(async move {
            backend.set_favorite(video2, favorited).await;
            Msg::FavoritesRefreshed(backend.store.favorites().await)
        });
        self.backend.hub.send(&json!({
            "type": "command",
            "action": "set_favorite",
            "value": favorited,
        }));
    }

    pub fn set_favorite_card(&mut self, video: VideoCard, favorited: bool) {
        if favorited {
            self.favorites.retain(|v| v.bvid != video.bvid);
            self.favorites.insert(0, video.clone());
        } else {
            self.favorites.retain(|v| v.bvid != video.bvid);
        }
        let backend = Arc::clone(&self.backend);
        let video2 = video;
        self.spawn_task(async move {
            backend.set_favorite(video2, favorited).await;
            Msg::FavoritesRefreshed(backend.store.favorites().await)
        });
        if favorited {
            self.push_toast("已加入收藏", ToastTone::Success);
        } else {
            self.push_toast("已取消收藏", ToastTone::Info);
        }
    }

    pub fn clear_favorites(&mut self) {
        let backend = Arc::clone(&self.backend);
        let old_bvids: Vec<String> = self.favorites.iter().map(|v| v.bvid.clone()).collect();
        for v in &self.favorites {
            if let Some(np) = &self.now_playing {
                if np.video.bvid == v.bvid {
                    self.backend
                        .hub
                        .send(&json!({"type": "command", "action": "set_favorite", "value": false}));
                    break;
                }
            }
        }
        let _ = old_bvids;
        self.favorites.clear();
        // 后端逐条取消，收藏量上限 200，直接复用全部现有条目
        let store = Arc::clone(&backend);
        self.spawn_task(async move {
            let favs = store.store.favorites().await;
            for v in favs {
                store.set_favorite(v, false).await;
            }
            Msg::FavoritesRefreshed(store.store.favorites().await)
        });
        self.push_toast("收藏夹已清空", ToastTone::Info);
    }

    pub fn remove_history_item(&mut self, bvid: &str) {
        self.history.retain(|h| h.video.bvid != bvid);
        let backend = Arc::clone(&self.backend);
        let bvid = bvid.to_string();
        self.spawn_task(async move {
            backend.store.remove_history(&bvid).await;
            Msg::HistoryRefreshed(backend.store.history().await)
        });
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.confirm_clear_history = false;
        let backend = Arc::clone(&self.backend);
        self.spawn_task(async move {
            backend.store.clear_history().await;
            Msg::HistoryRefreshed(backend.store.history().await)
        });
        self.push_toast("观看历史已清空", ToastTone::Info);
    }

    pub fn refresh_current(&mut self) {
        match self.route {
            Route::Explore => {
                let cat = self.category.clone();
                self.load_feed(&cat, true);
                self.send_route_explore();
                self.push_toast("正在刷新星轨画廊…", ToastTone::Info);
            }
            Route::Watch => {
                let Some(np) = &self.now_playing else {
                    return;
                };
                let card = np.video.clone();
                let resume = np.time;
                self.start_watch(card, resume, true);
                self.push_toast("正在重新载入 3D 放映厅…", ToastTone::Info);
            }
            Route::Search => {
                if self.search_keyword.is_empty() {
                    return;
                }
                let kw = self.search_keyword.clone();
                let page = self.search_page;
                self.run_search(kw, page);
            }
            Route::Favorites | Route::History | Route::Settings => {
                self.spawn_snapshot();
                self.push_toast("已刷新本地数据", ToastTone::Info);
            }
            Route::Downloads => {
                self.refresh_downloads();
                self.push_toast("正在刷新下载列表…", ToastTone::Info);
            }
        }
    }

    pub fn open_video_in_bilibili(&self) {
        if let Some(np) = &self.now_playing {
            let url = format!("https://www.bilibili.com/video/{}", np.video.bvid);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("cmd")
                    .args(["/C", "start", "", &url])
                    .creation_flags(0x0800_0000)
                    .spawn();
            }
        }
    }

    pub fn relaunch_stage(&mut self) {
        self.stage.relaunch();
        self.stage_connected = false;
        self.stage_ready = false;
        self.pending_open = None;
        if self.immersive {
            self.immersive = false;
            self.stage.write_layout(false);
        }
        self.push_toast("正在重启 3D 舞台…", ToastTone::Info);
    }

    pub fn open_web_version(&self) {
        open_in_browser(self.backend.port());
    }

    pub fn save_login(&mut self) {
        let value = self.sessdata_input.trim().to_string();
        self.sessdata_input.clear();
        self.apply_settings(SettingsPatch {
            sessdata: Some(value.clone()),
            ..Default::default()
        });
        if value.is_empty() {
            self.push_toast("未填写 SESSDATA，仍保持匿名访问", ToastTone::Info);
        } else {
            self.push_toast("登录态已保存，正在校验账号…", ToastTone::Success);
        }
    }

    pub fn clear_login(&mut self) {
        self.sessdata_input.clear();
        self.apply_settings(SettingsPatch {
            sessdata: Some(String::new()),
            ..Default::default()
        });
        self.push_toast("已清除 SESSDATA，恢复匿名访问", ToastTone::Info);
    }

    // ------------------------------------------------------------------
    // 舞台事件
    // ------------------------------------------------------------------

    fn handle_stage_event(&mut self, v: Value) {
        let ty = v["type"].as_str().unwrap_or("").to_string();
        match ty.as_str() {
            "stage_ready" => {
                self.stage_connected = true;
                self.stage_ready = true;
                self.stage.connected = true;
                self.sync_settings_to_stage();
                if let Some((bvid, resume)) = self.pending_open.take() {
                    if let Some(np) = &self.now_playing {
                        if np.video.bvid == bvid {
                            let video = np.video.clone();
                            self.backend.hub.send(&json!({
                                "type": "open_video",
                                "bvid": bvid,
                                "resume": resume,
                                "video": video,
                                "autoplay": true,
                            }));
                        }
                    }
                } else if self.route == Route::Watch {
                    self.send_open_or_pending();
                } else {
                    self.send_route_explore();
                }
                self.apply_stage_layout();
                if self.fullscreen {
                    self.send_layout_flag();
                }
                self.sync_stage_visibility();
            }
            "stage_route" => self.handle_stage_route(&v),
            "playback" => self.handle_playback(&v),
            "favorite_changed" => self.handle_favorite_changed(&v),
            "request_immersive" => {
                let value = v["value"].as_bool().unwrap_or(false);
                self.set_immersive(value);
            }
            "request_fullscreen" => {
                let value = v["value"].as_bool().unwrap_or(!self.fullscreen);
                self.set_fullscreen(value);
            }
            "toast" => {
                let msg = v["message"].as_str().unwrap_or("").to_string();
                if !msg.is_empty() {
                    let tone = match v["tone"].as_str().unwrap_or("info") {
                        "success" => ToastTone::Success,
                        "error" => ToastTone::Error,
                        _ => ToastTone::Info,
                    };
                    self.push_toast(msg, tone);
                }
            }
            "open_video_failed" => {
                let err = v["error"].as_str().unwrap_or("无法获取播放地址");
                if let Some(np) = &mut self.now_playing {
                    np.playing = false;
                    np.stage_error = Some(err.to_string());
                }
                self.push_toast(format!("播放失败：{err}"), ToastTone::Error);
            }
            _ => {}
        }
    }

    fn handle_stage_route(&mut self, v: &Value) {
        match v["route"].as_str().unwrap_or("") {
            "watch" => {
                let card = serde_json::from_value::<VideoCard>(v["video"].clone()).ok();
                let Some(card) = card.filter(|c| !c.bvid.is_empty()) else {
                    return;
                };
                if let Some(cat) = v["category"].as_str() {
                    if let Some(info) = category_info(cat) {
                        self.category = info.id.to_string();
                        self.cat_sel = info.id.to_string();
                        if info.group_rid != 0 {
                            self.zone_expanded = Some(info.group_rid);
                        }
                    }
                }
                if let Some(pos) = self.queue.iter().position(|x| x.bvid == card.bvid) {
                    self.queue_idx = pos;
                } else {
                    self.queue = vec![card.clone()];
                    self.queue_idx = 0;
                    self.queue_origin = "stage".into();
                }
                let resume = v["resume"].as_f64().unwrap_or(0.0).max(0.0);
                let duration = card.duration as f64;
                self.now_playing = Some(NowPlaying {
                    video: card,
                    playing: true,
                    time: resume,
                    duration: duration.max(0.0),
                    quality: "高清 720P".into(),
                    stage_error: None,
                });
                self.pending_open = None;
                self.route = Route::Watch;
                self.nav_sel = Route::Watch;
                self.sync_stage_visibility();
            }
            "explore" => {
                if let Some(cat) = v["category"].as_str() {
                    if let Some(info) = category_info(cat) {
                        let id = info.id;
                        let changed = self.category != id;
                        self.category = id.to_string();
                        self.cat_sel = id.to_string();
                        if info.group_rid != 0 {
                            self.zone_expanded = Some(info.group_rid);
                        }
                        if changed {
                            self.queue_origin = "feed".into();
                            self.load_feed(id, false);
                        }
                    }
                }
                if let Some(np) = &mut self.now_playing {
                    np.playing = false;
                }
                self.route = Route::Explore;
                self.nav_sel = Route::Explore;
                self.sync_stage_visibility();
            }
            _ => {}
        }
    }

    fn handle_playback(&mut self, v: &Value) {
        let bvid = v["bvid"].as_str().unwrap_or("");
        let mut switched = false;
        {
            let Some(np) = self.now_playing.as_mut() else {
                return;
            };
            if !bvid.is_empty() && np.video.bvid != bvid {
                // 舞台切换到了别的视频（例如队列自动连播）：同步视频卡片与队列索引。
                let Ok(card) = serde_json::from_value::<VideoCard>(v["video"].clone()) else {
                    return;
                };
                if card.bvid != bvid {
                    return;
                }
                np.video = card;
                np.time = 0.0;
                switched = true;
            } else if let Some(card_val) = v.get("video") {
                if let Ok(card) = serde_json::from_value::<VideoCard>(card_val.clone()) {
                    if card.bvid == np.video.bvid {
                        np.video = card;
                    }
                }
            }
        }
        if switched {
            if let Some(pos) = self.queue.iter().position(|x| x.bvid == bvid) {
                self.queue_idx = pos;
            }
        }
        let Some(np) = self.now_playing.as_mut() else {
            return;
        };
        if let Some(t) = v["time"].as_f64() {
            np.time = t.max(0.0);
        }
        if let Some(d) = v["duration"].as_f64() {
            if d > 0.0 {
                np.duration = d;
            }
        }
        if let Some(p) = v["playing"].as_bool() {
            np.playing = p;
        }
        if let Some(q) = v["quality"].as_str() {
            if !q.is_empty() {
                np.quality = q.to_string();
            }
        }
        if let Some(err) = v["error"].as_str() {
            np.stage_error = if err.is_empty() { None } else { Some(err.to_string()) };
        }
        if v["ended"].as_bool().unwrap_or(false) {
            np.playing = false;
        }
        if v["auto_advance"].as_bool().unwrap_or(false) {
            // 舞台播完自动连播：同步 CPUI 的队列索引
            if let Some(pos) = self.queue.iter().position(|x| x.bvid == np.video.bvid) {
                self.queue_idx = pos;
            }
        }
    }

    fn handle_favorite_changed(&mut self, v: &Value) {
        let bvid = v["bvid"].as_str().unwrap_or("").to_string();
        if bvid.is_empty() {
            return;
        }
        let favorited = v["favorited"].as_bool().unwrap_or(false);
        let already = self.is_favorite(&bvid);
        if favorited == already {
            // 与 CPUI 本地状态一致（例如由 CPUI 自己发起的切换回显），不重复提示
            return;
        }
        if favorited {
            let card = serde_json::from_value::<VideoCard>(v["video"].clone())
                .ok()
                .filter(|c| c.bvid == bvid)
                .or_else(|| {
                    self.now_playing
                        .as_ref()
                        .filter(|np| np.video.bvid == bvid)
                        .map(|np| np.video.clone())
                });
            if let Some(card) = card {
                self.favorites.retain(|x| x.bvid != bvid);
                self.favorites.insert(0, card);
                self.favorites.truncate(200);
            }
            self.push_toast("已收藏到本地收藏夹", ToastTone::Success);
        } else {
            self.favorites.retain(|x| x.bvid != bvid);
            self.push_toast("已取消收藏", ToastTone::Info);
        }
        self.spawn_snapshot();
    }
}