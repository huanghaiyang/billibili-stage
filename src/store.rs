//! 本地持久化：收藏、历史、设置；以及图片内存缓存与上游地址白名单。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::protocol::{
    HistoryItem, PublicSettings, Settings, SettingsPatch, StateSnapshot, VideoCard,
};
use crate::util::now_ts;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Persisted {
    #[serde(default)]
    pub favorites: Vec<VideoCard>,
    #[serde(default)]
    pub history: Vec<HistoryItem>,
    #[serde(default)]
    pub settings: Settings,
}

pub struct Store {
    path: PathBuf,
    data_dir: PathBuf,
    inner: RwLock<Persisted>,
}

impl Store {
    pub fn load(data_dir: &Path) -> Self {
        let _ = std::fs::create_dir_all(data_dir);
        let path = data_dir.join("state.json");
        let persisted = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Persisted>(&bytes).ok())
            .unwrap_or_default();
        Self {
            path,
            data_dir: data_dir.to_path_buf(),
            inner: RwLock::new(persisted),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    async fn persist(&self, snapshot: &Persisted) {
        let Ok(bytes) = serde_json::to_vec_pretty(snapshot) else {
            return;
        };
        let tmp = self.path.with_extension("json.tmp");
        if tokio::fs::write(&tmp, &bytes).await.is_ok() {
            let _ = tokio::fs::rename(&tmp, &self.path).await;
        }
    }

    pub async fn snapshot(&self) -> Persisted {
        self.inner.read().await.clone()
    }

    pub async fn settings(&self) -> Settings {
        self.inner.read().await.settings.clone()
    }

    pub async fn favorites(&self) -> Vec<VideoCard> {
        self.inner.read().await.favorites.clone()
    }

    pub async fn history(&self) -> Vec<HistoryItem> {
        self.inner.read().await.history.clone()
    }

    pub async fn is_favorite(&self, bvid: &str) -> bool {
        self.inner.read().await.favorites.iter().any(|v| v.bvid == bvid)
    }

    /// 返回操作后的收藏状态。
    pub async fn set_favorite(&self, video: VideoCard, favorited: bool) -> bool {
        let snapshot = {
            let mut inner = self.inner.write().await;
            inner.favorites.retain(|v| v.bvid != video.bvid);
            if favorited {
                inner.favorites.insert(0, video);
                inner.favorites.truncate(200);
            }
            inner.clone()
        };
        self.persist(&snapshot).await;
        favorited
    }

    /// 记录观看进度并返回更新后的历史条目。
    pub async fn record_progress(
        &self,
        video: Option<VideoCard>,
        bvid: &str,
        progress: f64,
        duration: f64,
    ) -> Option<HistoryItem> {
        if bvid.is_empty() {
            return None;
        }
        let progress = progress.max(0.0);
        let duration = duration.max(0.0);
        let (item, snapshot) = {
            let mut inner = self.inner.write().await;
            let existing = inner.history.iter().find(|h| h.video.bvid == bvid).cloned();
            let mut card = video
                .or_else(|| existing.as_ref().map(|h| h.video.clone()))
                .or_else(|| inner.favorites.iter().find(|v| v.bvid == bvid).cloned())?;
            if card.bvid.is_empty() {
                card.bvid = bvid.to_string();
            }
            if let Some(h) = &existing {
                if card.title.is_empty() || card.title == bvid {
                    card.title = h.video.title.clone();
                }
                if card.pic.is_empty() {
                    card.pic = h.video.pic.clone();
                }
                if card.author.is_empty() {
                    card.author = h.video.author.clone();
                }
                if card.duration == 0 {
                    card.duration = h.video.duration;
                }
            }
            let item = HistoryItem {
                video: card,
                progress,
                duration: if duration > 0.0 { duration } else { existing.as_ref().map(|h| h.duration).unwrap_or(0.0) },
                watched_at: now_ts(),
            };
            inner.history.retain(|h| h.video.bvid != bvid);
            inner.history.insert(0, item.clone());
            inner.history.truncate(60);
            (item, inner.clone())
        };
        self.persist(&snapshot).await;
        Some(item)
    }

    pub async fn remove_history(&self, bvid: &str) {
        let snapshot = {
            let mut inner = self.inner.write().await;
            inner.history.retain(|h| h.video.bvid != bvid);
            inner.clone()
        };
        self.persist(&snapshot).await;
    }

    pub async fn clear_history(&self) {
        let snapshot = {
            let mut inner = self.inner.write().await;
            inner.history.clear();
            inner.clone()
        };
        self.persist(&snapshot).await;
    }

    pub async fn patch_settings(&self, patch: SettingsPatch) -> Settings {
        let snapshot = {
            let mut inner = self.inner.write().await;
            let s = &mut inner.settings;
            if let Some(v) = patch.sessdata {
                s.sessdata = v.trim().to_string();
            }
            if let Some(v) = patch.stage_quality {
                let v = v.trim().to_ascii_lowercase();
                s.stage_quality = match v.as_str() {
                    "high" | "balanced" | "low" => v,
                    _ => "balanced".into(),
                };
            }
            if let Some(v) = patch.stage_glow {
                s.stage_glow = v;
            }
            if let Some(v) = patch.auto_rotate {
                s.auto_rotate = v;
            }
            if let Some(v) = patch.danmaku {
                s.danmaku = v;
            }
            if let Some(v) = patch.volume {
                s.volume = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.85 };
            }
            if let Some(v) = patch.video_quality {
                let raw = v.trim().to_ascii_lowercase();
                s.video_quality = if raw.is_empty() || raw == "auto" {
                    "auto".into()
                } else {
                    match crate::protocol::parse_quality_pref(&raw) {
                        Some(qn) => crate::protocol::quality_pref_for_qn(qn),
                        None => "auto".into(),
                    }
                };
            }
            if let Some(v) = patch.danmaku_opacity {
                s.danmaku_opacity = if v.is_finite() { v.clamp(0.3, 1.0) } else { 0.85 };
            }
            if let Some(v) = patch.danmaku_scale {
                s.danmaku_scale = if v.is_finite() { v.clamp(0.7, 1.6) } else { 1.0 };
            }
            if let Some(v) = patch.danmaku_speed {
                s.danmaku_speed = if v.is_finite() { v.clamp(0.5, 2.0) } else { 1.0 };
            }
            if let Some(v) = patch.danmaku_density {
                s.danmaku_density = match v.trim().to_ascii_lowercase().as_str() {
                    "sparse" => "sparse",
                    "dense" => "dense",
                    _ => "normal",
                }
                .into();
            }
            if let Some(v) = patch.danmaku_area {
                s.danmaku_area = match v.trim().to_ascii_lowercase().as_str() {
                    "half" => "half",
                    _ => "full",
                }
                .into();
            }
            if let Some(v) = patch.download_dir {
                let v = v.trim();
                s.download_dir = if v.chars().count() > 260 {
                    v.chars().take(260).collect()
                } else {
                    v.to_string()
                };
            }
            inner.clone()
        };
        self.persist(&snapshot).await;
        snapshot.settings
    }

    pub async fn state_snapshot(&self, account: crate::protocol::AccountInfo, version: &str) -> StateSnapshot {
        let inner = self.inner.read().await.clone();
        StateSnapshot {
            favorites: inner.favorites,
            history: inner.history,
            settings: PublicSettings::from(&inner.settings),
            account,
            data_dir: self.data_dir.to_string_lossy().to_string(),
            version: version.to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// 图片内存缓存
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct ImageCache {
    inner: Mutex<ImageCacheInner>,
}

#[derive(Default)]
struct ImageCacheInner {
    map: HashMap<String, Arc<Vec<u8>>>,
    order: VecDeque<String>,
    cap: usize,
}

impl ImageCache {
    pub fn new(cap: usize) -> Self {
        Self {
            inner: Mutex::new(ImageCacheInner {
                map: HashMap::new(),
                order: VecDeque::new(),
                cap: cap.max(16),
            }),
        }
    }

    pub fn get(&self, key: &str) -> Option<Arc<Vec<u8>>> {
        self.inner.lock().ok()?.map.get(key).cloned()
    }

    pub fn put(&self, key: String, data: Arc<Vec<u8>>) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        if inner.map.contains_key(&key) {
            return;
        }
        if inner.map.len() >= inner.cap {
            if let Some(old) = inner.order.pop_front() {
                inner.map.remove(&old);
            }
        }
        inner.order.push_back(key.clone());
        inner.map.insert(key, data);
    }
}

/// 只允许代理 B 站与哔哩哔哩 CDN 域名，避免本地代理被当作任意 SSRF 跳板。
pub fn is_allowed_host(url: &str) -> bool {
    const SUFFIXES: &[&str] = &[
        "hdslb.com",
        "bilibili.com",
        "bilivideo.com",
        "bilivideo.cn",
        "biliapi.net",
        "biliapi.com",
        "akamaized.net",
        "szbdyd.com",
        "biliimg.com",
    ];
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    SUFFIXES
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bili-stage-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn card(bvid: &str, title: &str) -> VideoCard {
        VideoCard {
            bvid: bvid.into(),
            title: title.into(),
            author: "UP".into(),
            duration: 100,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn favorites_and_history_persist_roundtrip() {
        let dir = tmp_dir("persist");
        {
            let store = Store::load(&dir);
            store.set_favorite(card("BV1a", "A"), true).await;
            store.set_favorite(card("BV1b", "B"), true).await;
            assert_eq!(store.favorites().await.len(), 2);
            store.set_favorite(card("BV1a", "A"), false).await;
            assert_eq!(store.favorites().await.len(), 1);
            store
                .record_progress(Some(card("BV1c", "C")), "BV1c", 12.5, 100.0)
                .await;
            store
                .record_progress(Some(card("BV1c", "C2")), "BV1c", 30.0, 100.0)
                .await;
            let hist = store.history().await;
            assert_eq!(hist.len(), 1);
            assert_eq!(hist[0].progress, 30.0);
            assert_eq!(hist[0].video.title, "C2");
            store.clear_history().await;
            assert!(store.history().await.is_empty());
            store.set_favorite(card("BV1z", "Z"), true).await;
        }
        let store = Store::load(&dir);
        let favs = store.favorites().await;
        assert_eq!(favs.len(), 2);
        assert_eq!(favs[0].bvid, "BV1z");
        assert_eq!(favs[1].bvid, "BV1b");
        assert!(store.path().exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn settings_are_clamped_and_sanitized() {
        let dir = tmp_dir("settings");
        let store = Store::load(&dir);
        let s = store
            .patch_settings(SettingsPatch {
                sessdata: Some("  abc123  ".into()),
                stage_quality: Some("ULTRA".into()),
                stage_glow: Some(false),
                auto_rotate: Some(false),
                danmaku: Some(false),
                volume: Some(9.0),
                video_quality: Some("1080P".into()),
                danmaku_opacity: Some(0.1),
                danmaku_scale: Some(9.0),
                danmaku_speed: Some(0.1),
                danmaku_density: Some("DENSE".into()),
                danmaku_area: Some("HALF".into()),
                download_dir: Some("  D:\\Videos\\BiliStage  ".into()),
            })
            .await;
        assert_eq!(s.sessdata, "abc123");
        assert_eq!(s.stage_quality, "balanced");
        assert!(!s.stage_glow);
        assert!(!s.auto_rotate);
        assert!(!s.danmaku);
        assert_eq!(s.volume, 1.0);
        assert_eq!(s.video_quality, "1080");
        assert_eq!(s.danmaku_opacity, 0.3);
        assert_eq!(s.danmaku_scale, 1.6);
        assert_eq!(s.danmaku_speed, 0.5);
        assert_eq!(s.danmaku_density, "dense");
        assert_eq!(s.danmaku_area, "half");
        assert_eq!(s.download_dir, "D:\\Videos\\BiliStage");
        // 扩展清晰度偏好：HDR 保存为 qn125，再次解析仍是 125
        let s = store
            .patch_settings(SettingsPatch { video_quality: Some("HDR".into()), ..Default::default() })
            .await;
        assert_eq!(s.video_quality, "qn125");
        assert_eq!(crate::protocol::parse_quality_pref(&s.video_quality), Some(125));
        // 非法枚举值回落到默认；NaN 不会破坏 JSON
        let s = store
            .patch_settings(SettingsPatch {
                video_quality: Some("bogus".into()),
                danmaku_opacity: Some(f64::NAN),
                danmaku_density: Some("ultra".into()),
                danmaku_area: Some("left".into()),
                ..Default::default()
            })
            .await;
        assert_eq!(s.video_quality, "auto");
        assert_eq!(s.danmaku_opacity, 0.85);
        assert_eq!(s.danmaku_density, "normal");
        assert_eq!(s.danmaku_area, "full");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn host_whitelist() {
        assert!(is_allowed_host("https://i0.hdslb.com/bfs/archive/a.jpg"));
        assert!(is_allowed_host("https://cn-tj-cu-01-01.bilivideo.com/x.mp4"));
        assert!(is_allowed_host("https://upos-sz-mirror.bilivideo.com/x.mp4"));
        assert!(!is_allowed_host("https://evil.com/x.mp4"));
        assert!(!is_allowed_host("https://hdslb.com.evil.com/x.jpg"));
        assert!(!is_allowed_host("file:///C:/secret.txt"));
        assert!(!is_allowed_host("http://127.0.0.1:8080/x"));
    }
}