//! 前后端共享的数据模型与协议常量。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategoryInfo {
    pub id: &'static str,
    pub label: &'static str,
    /// 排行榜分区 rid；`popular` 分类走热门接口，此值忽略。
    pub rid: u32,
    /// `popular` 或 `ranking`
    pub kind: &'static str,
    pub blurb: &'static str,
}

/// 侧栏 3D 星轨画廊可切换的内容分区。
pub const CATEGORIES: &[CategoryInfo] = &[
    CategoryInfo { id: "popular", label: "热门", rid: 0, kind: "popular", blurb: "全站正在流行" },
    CategoryInfo { id: "all", label: "全站排行", rid: 0, kind: "ranking", blurb: "全站综合榜" },
    CategoryInfo { id: "animation", label: "动画", rid: 1, kind: "ranking", blurb: "番剧与手书" },
    CategoryInfo { id: "music", label: "音乐", rid: 3, kind: "ranking", blurb: "原创与翻唱" },
    CategoryInfo { id: "game", label: "游戏", rid: 4, kind: "ranking", blurb: "实况与攻略" },
    CategoryInfo { id: "knowledge", label: "知识", rid: 36, kind: "ranking", blurb: "社科 · 科普" },
    CategoryInfo { id: "digital", label: "数码", rid: 188, kind: "ranking", blurb: "硬件与评测" },
    CategoryInfo { id: "film", label: "影视", rid: 181, kind: "ranking", blurb: "剪辑与解说" },
    CategoryInfo { id: "food", label: "美食", rid: 211, kind: "ranking", blurb: "探店与料理" },
];

pub fn category_info(id: &str) -> Option<CategoryInfo> {
    CATEGORIES.iter().copied().find(|c| c.id == id)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct VideoCard {
    pub bvid: String,
    #[serde(default)]
    pub aid: u64,
    #[serde(default)]
    pub cid: Option<u64>,
    pub title: String,
    #[serde(default)]
    pub desc: String,
    #[serde(default)]
    pub pic: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub author_face: String,
    #[serde(default)]
    pub mid: u64,
    #[serde(default)]
    pub duration: u32,
    #[serde(default)]
    pub pubdate: i64,
    #[serde(default)]
    pub tid: u32,
    #[serde(default)]
    pub tname: String,
    #[serde(default)]
    pub view: u64,
    #[serde(default)]
    pub danmaku: u64,
    #[serde(default)]
    pub like: u64,
    #[serde(default)]
    pub reply: u64,
    #[serde(default)]
    pub favorite: u64,
    #[serde(default)]
    pub coin: u64,
    #[serde(default)]
    pub share: u64,
    #[serde(default)]
    pub rcmd_reason: String,
    #[serde(default)]
    pub score: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FeedResponse {
    pub category: String,
    pub kind: String,
    pub label: String,
    pub blurb: String,
    pub items: Vec<VideoCard>,
    pub fetched_at: i64,
    pub source: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SearchResponse {
    pub keyword: String,
    pub page: u32,
    pub pages: u32,
    pub total: u64,
    pub items: Vec<VideoCard>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct VideoPage {
    pub cid: u64,
    pub page: i32,
    pub part: String,
    pub duration: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VideoDetail {
    pub video: VideoCard,
    pub cid: u64,
    pub pages: Vec<VideoPage>,
    pub desc: String,
    pub tags: Vec<String>,
    pub fetched_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlayInfo {
    pub bvid: String,
    pub cid: u64,
    pub quality: u32,
    pub quality_label: String,
    pub format: String,
    pub duration: u32,
    /// 经本地 `/api/media?u=...` 代理后的可播放地址（最多 3 段）。
    pub urls: Vec<String>,
    pub segments: Vec<f64>,
    pub size: u64,
    pub accept_quality: Vec<u32>,
    pub accept_description: Vec<String>,
    pub logged_in: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CommentItem {
    pub id: u64,
    pub author: String,
    pub avatar: String,
    pub message: String,
    pub like: u64,
    pub ctime: i64,
    pub is_up: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CommentsResponse {
    pub total: u64,
    pub items: Vec<CommentItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountInfo {
    pub logged_in: bool,
    pub uname: String,
    pub mid: u64,
    pub face: String,
    pub level: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    /// 可选：浏览器里复制的 B 站 SESSDATA，用于解锁更高画质。
    #[serde(default)]
    pub sessdata: String,
    /// high / balanced / low
    #[serde(default = "default_quality")]
    pub stage_quality: String,
    #[serde(default = "default_true")]
    pub auto_rotate: bool,
    #[serde(default = "default_true")]
    pub danmaku: bool,
    #[serde(default = "default_volume")]
    pub volume: f64,
}

fn default_quality() -> String {
    "balanced".into()
}
fn default_true() -> bool {
    true
}
fn default_volume() -> f64 {
    0.85
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sessdata: String::new(),
            stage_quality: default_quality(),
            auto_rotate: true,
            danmaku: true,
            volume: default_volume(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PublicSettings {
    pub sessdata_set: bool,
    pub sessdata_tail: String,
    pub stage_quality: String,
    pub auto_rotate: bool,
    pub danmaku: bool,
    pub volume: f64,
}

impl From<&Settings> for PublicSettings {
    fn from(s: &Settings) -> Self {
        let trimmed = s.sessdata.trim();
        Self {
            sessdata_set: !trimmed.is_empty(),
            sessdata_tail: if trimmed.len() > 6 {
                trimmed[trimmed.len() - 6..].to_string()
            } else {
                String::new()
            },
            stage_quality: s.stage_quality.clone(),
            auto_rotate: s.auto_rotate,
            danmaku: s.danmaku,
            volume: s.volume,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SettingsPatch {
    #[serde(default)]
    pub sessdata: Option<String>,
    #[serde(default)]
    pub stage_quality: Option<String>,
    #[serde(default)]
    pub auto_rotate: Option<bool>,
    #[serde(default)]
    pub danmaku: Option<bool>,
    #[serde(default)]
    pub volume: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HistoryItem {
    pub video: VideoCard,
    pub progress: f64,
    pub duration: f64,
    pub watched_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StateSnapshot {
    pub favorites: Vec<VideoCard>,
    pub history: Vec<HistoryItem>,
    pub settings: PublicSettings,
    pub account: AccountInfo,
    pub data_dir: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FavoriteRequest {
    pub video: VideoCard,
    pub favorited: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressRequest {
    pub video: Option<VideoCard>,
    pub bvid: String,
    pub progress: f64,
    pub duration: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RelatedResponse {
    pub items: Vec<VideoCard>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ApiError {
    pub error: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_have_unique_ids_and_known_kinds() {
        let mut ids: Vec<&str> = CATEGORIES.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), CATEGORIES.len());
        assert!(CATEGORIES.iter().all(|c| c.kind == "popular" || c.kind == "ranking"));
        assert_eq!(category_info("game").unwrap().rid, 4);
        assert!(category_info("nope").is_none());
    }

    #[test]
    fn public_settings_masks_sessdata() {
        let s = Settings { sessdata: "abcdef1234567890".into(), ..Settings::default() };
        let p = PublicSettings::from(&s);
        assert!(p.sessdata_set);
        assert_eq!(p.sessdata_tail, "567890");
        assert!(!serde_json::to_string(&p).unwrap().contains("abcdef"));
    }
}