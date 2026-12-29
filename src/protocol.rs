//! 前后端共享的数据模型与协议常量。

use serde::{Deserialize, Serialize};

/// 二级分区（B 站 v1 分区体系的 tid）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubZone {
    pub id: &'static str,
    pub label: &'static str,
    pub tid: u32,
}

const fn sub(id: &'static str, label: &'static str, tid: u32) -> SubZone {
    SubZone { id, label, tid }
}

/// 主分区 / 特殊分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategoryInfo {
    pub id: &'static str,
    pub label: &'static str,
    /// 分区 tid；`popular` 分类走热门接口，此值忽略。
    pub rid: u32,
    /// `popular`（热门）| `ranking`（主分区，优先排行榜）| `zone`（二级分区，走分区投稿流）
    pub kind: &'static str,
    pub blurb: &'static str,
    /// CPUI 与前端共用的图标键。
    pub icon: &'static str,
    /// 该主分区下的二级分区；`popular` / `all` 为空。
    pub subs: &'static [SubZone],
}

/// 解析后的分类（主分类或二级分区都能命中）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCategory {
    pub id: &'static str,
    pub label: &'static str,
    pub rid: u32,
    pub kind: &'static str,
    pub blurb: String,
    pub icon: &'static str,
    /// 所属主分区 rid：二级分区指向父主分区，带子分区的主分区指向自身，`popular`/`all` 为 0。
    pub group_rid: u32,
    pub parent_label: &'static str,
}

/// B 站 v1 全量内容分区：热门 + 全站排行 + 21 个主分区（共 128 个二级分区）。
/// 顺序与 B 站分区表一致；已有分类 id（popular/all/animation/music/game/knowledge/digital/film/food）保持不变。
pub const CATEGORIES: &[CategoryInfo] = &[
    CategoryInfo { id: "popular", label: "热门", rid: 0, kind: "popular", blurb: "全站正在流行", icon: "flame", subs: &[] },
    CategoryInfo { id: "all", label: "全站排行", rid: 0, kind: "ranking", blurb: "全站综合榜", icon: "star", subs: &[] },
    CategoryInfo {
        id: "animation", label: "动画", rid: 1, kind: "ranking", blurb: "手书 · MAD · 动漫杂谈", icon: "film",
        subs: &[
            sub("sub-24", "MAD·AMV", 24),
            sub("sub-25", "MMD·3D", 25),
            sub("sub-47", "同人·手书", 47),
            sub("sub-257", "配音", 257),
            sub("sub-210", "手办·模玩", 210),
            sub("sub-86", "特摄", 86),
            sub("sub-253", "动漫杂谈", 253),
            sub("sub-27", "综合", 27),
        ],
    },
    CategoryInfo {
        id: "bangumi", label: "番剧", rid: 13, kind: "ranking", blurb: "新番 · 完结动画 · 官方延伸", icon: "playSquare",
        subs: &[
            sub("sub-51", "资讯", 51),
            sub("sub-152", "官方延伸", 152),
            sub("sub-32", "完结动画", 32),
            sub("sub-33", "连载动画", 33),
        ],
    },
    CategoryInfo {
        id: "guochuang", label: "国创", rid: 167, kind: "ranking", blurb: "国产动画 · 原创 · 布袋戏", icon: "sparkle",
        subs: &[
            sub("sub-153", "国产动画", 153),
            sub("sub-168", "国产原创相关", 168),
            sub("sub-169", "布袋戏", 169),
            sub("sub-170", "资讯", 170),
            sub("sub-195", "动态漫·广播剧", 195),
        ],
    },
    CategoryInfo {
        id: "music", label: "音乐", rid: 3, kind: "ranking", blurb: "原创 · 翻唱 · 演奏", icon: "music",
        subs: &[
            sub("sub-28", "原创音乐", 28),
            sub("sub-29", "音乐现场", 29),
            sub("sub-31", "翻唱", 31),
            sub("sub-59", "演奏", 59),
            sub("sub-243", "乐评盘点", 243),
            sub("sub-30", "VOCALOID·UTAU", 30),
            sub("sub-193", "MV", 193),
            sub("sub-266", "音乐粉丝饭拍", 266),
            sub("sub-265", "AI音乐", 265),
            sub("sub-267", "电台", 267),
            sub("sub-244", "音乐教学", 244),
            sub("sub-130", "音乐综合", 130),
        ],
    },
    CategoryInfo {
        id: "dance", label: "舞蹈", rid: 129, kind: "ranking", blurb: "宅舞 · 街舞 · 国风", icon: "musicNote",
        subs: &[
            sub("sub-20", "宅舞", 20),
            sub("sub-198", "街舞", 198),
            sub("sub-199", "明星舞蹈", 199),
            sub("sub-200", "国风舞蹈", 200),
            sub("sub-255", "颜值·网红舞", 255),
            sub("sub-154", "舞蹈综合", 154),
            sub("sub-156", "舞蹈教程", 156),
        ],
    },
    CategoryInfo {
        id: "game", label: "游戏", rid: 4, kind: "ranking", blurb: "实况 · 电竞 · 手游", icon: "rocket",
        subs: &[
            sub("sub-17", "单机游戏", 17),
            sub("sub-171", "电子竞技", 171),
            sub("sub-172", "手机游戏", 172),
            sub("sub-65", "网络游戏", 65),
            sub("sub-173", "桌游棋牌", 173),
            sub("sub-121", "GMV", 121),
            sub("sub-136", "音游", 136),
            sub("sub-19", "Mugen", 19),
        ],
    },
    CategoryInfo {
        id: "knowledge", label: "知识", rid: 36, kind: "ranking", blurb: "科普 · 历史 · 财经", icon: "lightbulb",
        subs: &[
            sub("sub-201", "科学科普", 201),
            sub("sub-124", "社科·法律·心理", 124),
            sub("sub-228", "人文历史", 228),
            sub("sub-207", "财经商业", 207),
            sub("sub-208", "校园学习", 208),
            sub("sub-209", "职业职场", 209),
            sub("sub-229", "设计·创意", 229),
            sub("sub-122", "野生技术协会", 122),
        ],
    },
    CategoryInfo {
        id: "digital", label: "科技", rid: 188, kind: "ranking", blurb: "数码 · 软件 · 计算机", icon: "cpu",
        subs: &[
            sub("sub-95", "数码", 95),
            sub("sub-230", "软件应用", 230),
            sub("sub-231", "计算机技术", 231),
            sub("sub-232", "科工机械", 232),
            sub("sub-233", "极客DIY", 233),
        ],
    },
    CategoryInfo {
        id: "sports", label: "运动", rid: 234, kind: "ranking", blurb: "篮球 · 足球 · 健身", icon: "award",
        subs: &[
            sub("sub-235", "篮球", 235),
            sub("sub-249", "足球", 249),
            sub("sub-164", "健身", 164),
            sub("sub-236", "竞技体育", 236),
            sub("sub-237", "运动文化", 237),
            sub("sub-238", "运动综合", 238),
        ],
    },
    CategoryInfo {
        id: "car", label: "汽车", rid: 223, kind: "ranking", blurb: "新车 · 评测 · 改装", icon: "truck",
        subs: &[
            sub("sub-258", "汽车知识科普", 258),
            sub("sub-227", "购车攻略", 227),
            sub("sub-247", "新能源车", 247),
            sub("sub-245", "赛车", 245),
            sub("sub-246", "改装玩车", 246),
            sub("sub-240", "摩托车", 240),
            sub("sub-248", "房车", 248),
            sub("sub-176", "汽车生活", 176),
        ],
    },
    CategoryInfo {
        id: "life", label: "生活", rid: 160, kind: "ranking", blurb: "搞笑 · 日常 · 手工", icon: "sun",
        subs: &[
            sub("sub-138", "搞笑", 138),
            sub("sub-254", "亲子", 254),
            sub("sub-250", "出行", 250),
            sub("sub-251", "三农", 251),
            sub("sub-239", "家居房产", 239),
            sub("sub-161", "手工", 161),
            sub("sub-162", "绘画", 162),
            sub("sub-21", "日常", 21),
        ],
    },
    CategoryInfo {
        id: "food", label: "美食", rid: 211, kind: "ranking", blurb: "制作 · 探店 · 测评", icon: "coffee",
        subs: &[
            sub("sub-76", "美食制作", 76),
            sub("sub-212", "美食侦探", 212),
            sub("sub-213", "美食测评", 213),
            sub("sub-214", "田园美食", 214),
            sub("sub-215", "美食记录", 215),
        ],
    },
    CategoryInfo {
        id: "animal", label: "动物圈", rid: 217, kind: "ranking", blurb: "喵星人 · 汪星人 · 野生动物", icon: "heart",
        subs: &[
            sub("sub-218", "喵星人", 218),
            sub("sub-219", "汪星人", 219),
            sub("sub-222", "小宠异宠", 222),
            sub("sub-221", "野生动物", 221),
            sub("sub-220", "动物二创", 220),
            sub("sub-75", "动物综合", 75),
        ],
    },
    CategoryInfo {
        id: "kichiku", label: "鬼畜", rid: 119, kind: "ranking", blurb: "鬼畜调教 · 音MAD · 剧场", icon: "zap",
        subs: &[
            sub("sub-22", "鬼畜调教", 22),
            sub("sub-26", "音MAD", 26),
            sub("sub-126", "人力VOCALOID", 126),
            sub("sub-216", "鬼畜剧场", 216),
            sub("sub-127", "教程演示", 127),
        ],
    },
    CategoryInfo {
        id: "fashion", label: "时尚", rid: 155, kind: "ranking", blurb: "美妆 · 穿搭 · 潮流", icon: "palette",
        subs: &[
            sub("sub-157", "美妆护肤", 157),
            sub("sub-252", "仿妆cos", 252),
            sub("sub-158", "穿搭", 158),
            sub("sub-159", "时尚潮流", 159),
        ],
    },
    CategoryInfo {
        id: "information", label: "资讯", rid: 202, kind: "ranking", blurb: "热点 · 环球 · 社会", icon: "globe",
        subs: &[
            sub("sub-203", "热点", 203),
            sub("sub-204", "环球", 204),
            sub("sub-205", "社会", 205),
            sub("sub-206", "综合", 206),
        ],
    },
    CategoryInfo {
        id: "ent", label: "娱乐", rid: 5, kind: "ranking", blurb: "综艺 · 明星 · 娱乐杂谈", icon: "smile",
        subs: &[
            sub("sub-241", "娱乐杂谈", 241),
            sub("sub-262", "CP安利", 262),
            sub("sub-263", "颜值安利", 263),
            sub("sub-242", "娱乐粉丝创作", 242),
            sub("sub-264", "娱乐资讯", 264),
            sub("sub-137", "明星综合", 137),
            sub("sub-71", "综艺", 71),
        ],
    },
    CategoryInfo {
        id: "film", label: "影视", rid: 181, kind: "ranking", blurb: "影视杂谈 · 剪辑 · 整活", icon: "video",
        subs: &[
            sub("sub-182", "影视杂谈", 182),
            sub("sub-183", "影视剪辑", 183),
            sub("sub-260", "影视整活", 260),
            sub("sub-259", "AI影像", 259),
            sub("sub-184", "预告·资讯", 184),
            sub("sub-85", "小剧场", 85),
            sub("sub-256", "短片", 256),
            sub("sub-261", "影视综合", 261),
        ],
    },
    CategoryInfo {
        id: "documentary", label: "纪录片", rid: 177, kind: "ranking", blurb: "人文 · 自然 · 军事", icon: "book",
        subs: &[
            sub("sub-37", "人文·历史", 37),
            sub("sub-178", "科学·探索·自然", 178),
            sub("sub-179", "军事", 179),
            sub("sub-180", "社会·美食·旅行", 180),
        ],
    },
    CategoryInfo {
        id: "movie", label: "电影", rid: 23, kind: "ranking", blurb: "华语 · 欧美 · 日本电影", icon: "film",
        subs: &[
            sub("sub-147", "华语电影", 147),
            sub("sub-145", "欧美电影", 145),
            sub("sub-146", "日本电影", 146),
            sub("sub-83", "其他国家", 83),
        ],
    },
    CategoryInfo {
        id: "tv", label: "电视剧", rid: 11, kind: "ranking", blurb: "国产剧 · 海外剧", icon: "monitor",
        subs: &[
            sub("sub-185", "国产剧", 185),
            sub("sub-187", "海外剧", 187),
        ],
    },
];

/// 按 id 解析分类：主分类或二级分区（`sub-<tid>`）都可以命中。
pub fn category_info(id: &str) -> Option<ResolvedCategory> {
    for c in CATEGORIES {
        if c.id == id {
            let group_rid = if c.subs.is_empty() { 0 } else { c.rid };
            return Some(ResolvedCategory {
                id: c.id,
                label: c.label,
                rid: c.rid,
                kind: c.kind,
                blurb: c.blurb.to_string(),
                icon: c.icon,
                group_rid,
                parent_label: c.label,
            });
        }
        if let Some(s) = c.subs.iter().find(|s| s.id == id) {
            return Some(ResolvedCategory {
                id: s.id,
                label: s.label,
                rid: s.tid,
                kind: "zone",
                blurb: format!("{} · 二级分区", c.label),
                icon: c.icon,
                group_rid: c.rid,
                parent_label: c.label,
            });
        }
    }
    None
}

/// 供前端独立版侧栏渲染的分区树。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SubCategoryView {
    pub id: String,
    pub label: String,
    pub tid: u32,
    pub blurb: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CategoryGroupView {
    pub id: String,
    pub label: String,
    pub rid: u32,
    pub kind: String,
    pub blurb: String,
    pub icon: String,
    pub subs: Vec<SubCategoryView>,
}

/// 导出完整分区树（热门 + 全站排行 + 21 个主分区及各自二级分区）。
pub fn category_groups() -> Vec<CategoryGroupView> {
    CATEGORIES
        .iter()
        .map(|c| CategoryGroupView {
            id: c.id.to_string(),
            label: c.label.to_string(),
            rid: c.rid,
            kind: c.kind.to_string(),
            blurb: c.blurb.to_string(),
            icon: c.icon.to_string(),
            subs: c
                .subs
                .iter()
                .map(|s| SubCategoryView {
                    id: s.id.to_string(),
                    label: s.label.to_string(),
                    tid: s.tid,
                    blurb: format!("{} · 二级分区", c.label),
                })
                .collect(),
        })
        .collect()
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

/// 一个本地视频下载任务。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DownloadJob {
    pub id: String,
    pub bvid: String,
    #[serde(default)]
    pub cid: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub cover: String,
    /// 创建任务时选定的保存目录（重试时刷新为当前设置；用于在切换下载目录后仍能安全删除旧成片）。
    #[serde(default)]
    pub dir: String,
    /// 实际下载的清晰度编号 qn。
    #[serde(default)]
    pub qn: u32,
    #[serde(default)]
    pub quality_label: String,
    /// queued / resolving / downloading / merging / done / error / canceled
    #[serde(default)]
    pub status: String,
    /// 当前阶段中文说明（解析地址 / 下载视频 / 下载音频 / 合流中 / 已完成…）
    #[serde(default)]
    pub phase: String,
    /// 总进度 0.0 ~ 1.0；总大小未知时按已下载字节估算（-1 表示未知）。
    #[serde(default)]
    pub progress: f64,
    #[serde(default)]
    pub downloaded: u64,
    #[serde(default)]
    pub total: u64,
    /// 实时速度（字节/秒）。
    #[serde(default)]
    pub speed: u64,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub note: String,
    /// 是否使用「自动（最高可得）」解析；用于失败/取消后重试。
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub needs_merge: bool,
    #[serde(default)]
    pub hdr: bool,
    #[serde(default)]
    pub dolby_vision: bool,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DownloadsResponse {
    pub items: Vec<DownloadJob>,
    /// 当前下载目录（默认 `<data_dir>/downloads`，可在设置中修改）。
    #[serde(default)]
    pub dir: String,
    /// 是否找到可用的 ffmpeg（DASH 音视频合流需要）。
    #[serde(default)]
    pub ffmpeg: bool,
    /// 正在进行的任务数。
    #[serde(default)]
    pub active: usize,
}

/// `POST /api/downloads` 请求体。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DownloadRequest {
    pub bvid: String,
    #[serde(default)]
    pub cid: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub cover: String,
    /// 清晰度偏好：auto / 720 / 480 / qn125 / HDR 等（与播放清晰度偏好同一套写法）。
    #[serde(default)]
    pub quality: Option<String>,
    /// 直接指定 qn（优先级高于 quality）。
    #[serde(default)]
    pub qn: Option<u32>,
}

/// 单个清晰度档位的真实可用性信息（来自 B 站 PC 端 `fnval=4048` 播放元数据）。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct QualityOption {
    /// B 站清晰度编号 qn（16/32/64/80/112/116/120/125/126/127）。
    pub qn: u32,
    /// 展示名（优先取 accept_description，如「高清 1080P60」「真彩 HDR」「杜比视界」）。
    pub label: String,
    /// 短名（360P / 720P / 1080P / 4K / HDR / 杜比视界 / 8K）。
    pub short: String,
    /// accept_description 原始展示名。
    #[serde(default)]
    pub description: String,
    /// support_formats.new_description（如「1080P 60帧」「4K 超高清」）。
    #[serde(default)]
    pub format_label: String,
    /// 角标（如「高码率」「60帧」）。
    #[serde(default)]
    pub superscript: String,
    /// 该档位可用编码（avc1 / hvc1 / av01 / dvh1）。
    #[serde(default)]
    pub codecs: Vec<String>,
    /// 是否 HDR 档位（哔哩哔哩「HDR 真彩」/ qn=125）。
    #[serde(default)]
    pub hdr: bool,
    /// 是否杜比视界（qn=126 / dvh1 编码）。
    #[serde(default)]
    pub dolby_vision: bool,
    /// 是否 8K（qn=127）。
    #[serde(default)]
    pub eight_k: bool,
    /// 当前登录态下能否直接播放（走现有单文件 MP4 / DASH 兜底）。
    #[serde(default)]
    pub playable: bool,
    /// 当前登录态下能否下载到这一档（单文件直下或 DASH 音视频合流）。
    #[serde(default)]
    pub downloadable: bool,
    /// 下载是否需音视频合流（仅 DASH 提供，需要 ffmpeg）。
    #[serde(default)]
    pub needs_merge: bool,
    /// DASH 视频流与音轨齐备：检测到 ffmpeg 时可后台合流为本地 MP4 并直接在放映厅播放。
    /// 后端会结合 ffmpeg 可用性把该档位的 `playable` / `note` 更新为最终结果。
    #[serde(default)]
    pub merge_playable: bool,
    /// 不可用原因 / 下载方式提示（「需登录」「需大会员」「需登录 · 大会员」等）。
    #[serde(default)]
    pub note: String,
    /// 展示用徽标：HDR / 杜比视界 / 4K / 60帧 / 高码率 / 8K / 杜比音效。
    #[serde(default)]
    pub tags: Vec<String>,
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
    /// 每段视频对应的备用 CDN 直链（与原始 `urls` 一一对应，仅本地代理内部重试使用，不下发给前端）。
    #[serde(default, skip_serializing)]
    pub backups: Vec<Vec<String>>,
    pub accept_quality: Vec<u32>,
    pub accept_description: Vec<String>,
    pub logged_in: bool,
    /// 本视频完整清晰度目录（含当前账号不可播 / 需登录 / 需大会员的高档位）。
    #[serde(default)]
    pub qualities: Vec<QualityOption>,
    /// 是否支持 HDR（任意档位为 HDR 真彩）。
    #[serde(default)]
    pub hdr: bool,
    /// 是否支持杜比视界。
    #[serde(default)]
    pub dolby_vision: bool,
    /// 是否提供杜比音效音轨。
    #[serde(default)]
    pub dolby_audio: bool,
    /// 汇总徽标：HDR / 杜比视界 / 8K / 4K / 60帧 / 高码率 / 杜比音效。
    #[serde(default)]
    pub support_tags: Vec<String>,
    /// 当前 `urls` 是否指向后台合流出的本地 MP4（`/api/merged/<id>`）。
    #[serde(default)]
    pub merged: bool,
    /// 合流尚未完成时的进度信息；完成后为 `None`，此时 `urls` 已是可播放的本地地址。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<MergeProgress>,
    /// DASH 实时混流播放信息：`urls` 为空且 `live` 存在时，前端用 MSE 边下边播 `/api/live/<id>.mp4`，
    /// 等待后台封装缓存完成后再次打开会自动命中 `/api/merged/<id>.mp4`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<LiveStreamInfo>,
}

/// DASH 实时混流（MSE fMP4）播放信息：`/api/play?merge=1` 选中 DASH 档位且成片尚未缓存完成时下发。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LiveStreamInfo {
    /// 合流缓存 id（与 `/api/merge/<id>`、`/api/merged/<id>.mp4` 相同）。
    pub id: String,
    /// 实时 fMP4 流地址（`/api/live/<id>.mp4`，chunked，随 ffmpeg 输出持续增长）。
    pub url: String,
    /// MSE `SourceBuffer` 的 MIME 串（如 `video/mp4; codecs="avc1.64001f,mp4a.40.2"`）。
    #[serde(default)]
    pub mime: String,
    /// 视频时长（秒），用于设置 MSE 的 `MediaSource.duration`，让播放条提前显示完整时长并可拖动。
    #[serde(default)]
    pub duration: f64,
    /// 实际播放清晰度 qn。
    #[serde(default)]
    pub quality: u32,
    #[serde(default)]
    pub quality_label: String,
}

/// 后台合流播放任务的状态快照：`/api/play?merge=1` 进行中时下发给前端轮询，`/api/merge/<id>` 也返回它。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct MergeProgress {
    /// 合流缓存 id（同时是 `/api/merged/<id>` 的文件名）。
    pub id: String,
    /// preparing / streaming / merging / done / error
    pub status: String,
    /// 中文阶段描述（如「实时混流传输中…」「封装本地缓存成片…」）。
    pub phase: String,
    /// 0.0 – 1.0
    pub progress: f64,
    /// 失败原因（status=error 时）。
    pub error: String,
    /// 实际合流/播放的清晰度 qn。
    pub quality: u32,
    pub quality_label: String,
    pub downloaded: u64,
    pub total: u64,
    /// 当前下载速度（字节/秒）。
    pub speed: u64,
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
    /// 3D 舞台炫光（Bloom 辉光后处理 + 银幕/小电视背后光晕）；关闭后画面更干净、GPU 占用更低
    #[serde(default = "default_true")]
    pub stage_glow: bool,
    #[serde(default = "default_true")]
    pub auto_rotate: bool,
    /// 弹幕总开关
    #[serde(default = "default_true")]
    pub danmaku: bool,
    #[serde(default = "default_volume")]
    pub volume: f64,
    /// 视频清晰度偏好：auto / 1080 / 720 / 480 / 360
    #[serde(default = "default_video_quality")]
    pub video_quality: String,
    /// 弹幕不透明度（0.3–1.0）
    #[serde(default = "default_danmaku_opacity")]
    pub danmaku_opacity: f64,
    /// 弹幕字号倍率（0.7–1.6）
    #[serde(default = "default_danmaku_scale")]
    pub danmaku_scale: f64,
    /// 弹幕滚动速度倍率（0.5–2.0）
    #[serde(default = "default_danmaku_speed")]
    pub danmaku_speed: f64,
    /// 弹幕密度：sparse / normal / dense
    #[serde(default = "default_danmaku_density")]
    pub danmaku_density: String,
    /// 弹幕显示区域：full（全屏）/ half（上半屏）
    #[serde(default = "default_danmaku_area")]
    pub danmaku_area: String,
    /// 下载目录；留空表示默认 `<data_dir>/downloads`。
    #[serde(default)]
    pub download_dir: String,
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
fn default_video_quality() -> String {
    "auto".into()
}
fn default_danmaku_opacity() -> f64 {
    0.85
}
fn default_danmaku_scale() -> f64 {
    1.0
}
fn default_danmaku_speed() -> f64 {
    1.0
}
fn default_danmaku_density() -> String {
    "normal".into()
}
fn default_danmaku_area() -> String {
    "full".into()
}

/// 把清晰度偏好（auto / 1080 / 720 / 480 / 360，或 qn 数字 / qn125 / hdr / 4k / 8k 等）解析成 B 站 `qn`。
/// `auto`（以及空串）请求 80，由 B 站按当前登录态返回实际可得的最高清晰度。
pub fn parse_quality_pref(raw: &str) -> Option<u32> {
    let lower = raw.trim().to_ascii_lowercase();
    let s = lower.trim();
    let direct = match s {
        "" | "auto" | "1080" | "1080p" | "80" => Some(80),
        "720" | "720p" | "64" => Some(64),
        "480" | "480p" | "32" => Some(32),
        "360" | "360p" | "16" => Some(16),
        "112" | "1080p+" | "1080plus" | "高码率" => Some(112),
        "116" | "1080p60" | "60fps" => Some(116),
        "120" | "4k" => Some(120),
        "125" | "hdr" => Some(125),
        "126" | "dolby" | "dolbyvision" => Some(126),
        "127" | "8k" => Some(127),
        _ => None,
    };
    if direct.is_some() {
        return direct;
    }
    let digit = s.strip_prefix("qn").unwrap_or(s);
    digit
        .parse::<u32>()
        .ok()
        .filter(|q| matches!(q, 16 | 32 | 64 | 80 | 112 | 116 | 120 | 125 | 126 | 127))
}

/// 把 `qn` 归一成设置里保存的清晰度偏好（16/32/64/80 用 360/480/720/1080，其他档位用 `qn<数字>`）。
pub fn quality_pref_for_qn(qn: u32) -> String {
    match qn {
        16 => "360".into(),
        32 => "480".into(),
        64 => "720".into(),
        80 => "1080".into(),
        other => format!("qn{other}"),
    }
}

/// 把 `qn` 归一成设置里保存的清晰度偏好 slug；不认识的清晰度返回 `None`。
pub fn quality_slug_for_qn(qn: u32) -> Option<&'static str> {
    match qn {
        80 | 112 | 116 | 120 | 125 | 126 | 127 => Some("1080"),
        64 => Some("720"),
        32 => Some("480"),
        16 => Some("360"),
        _ => None,
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sessdata: String::new(),
            stage_quality: default_quality(),
            stage_glow: true,
            auto_rotate: true,
            danmaku: true,
            volume: default_volume(),
            video_quality: default_video_quality(),
            danmaku_opacity: default_danmaku_opacity(),
            danmaku_scale: default_danmaku_scale(),
            danmaku_speed: default_danmaku_speed(),
            danmaku_density: default_danmaku_density(),
            danmaku_area: default_danmaku_area(),
            download_dir: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PublicSettings {
    pub sessdata_set: bool,
    pub sessdata_tail: String,
    pub stage_quality: String,
    pub stage_glow: bool,
    pub auto_rotate: bool,
    pub danmaku: bool,
    pub volume: f64,
    pub video_quality: String,
    pub danmaku_opacity: f64,
    pub danmaku_scale: f64,
    pub danmaku_speed: f64,
    pub danmaku_density: String,
    pub danmaku_area: String,
    pub download_dir: String,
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
            stage_glow: s.stage_glow,
            auto_rotate: s.auto_rotate,
            danmaku: s.danmaku,
            volume: s.volume,
            video_quality: s.video_quality.clone(),
            danmaku_opacity: s.danmaku_opacity,
            danmaku_scale: s.danmaku_scale,
            danmaku_speed: s.danmaku_speed,
            danmaku_density: s.danmaku_density.clone(),
            danmaku_area: s.danmaku_area.clone(),
            download_dir: s.download_dir.clone(),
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
    pub stage_glow: Option<bool>,
    #[serde(default)]
    pub auto_rotate: Option<bool>,
    #[serde(default)]
    pub danmaku: Option<bool>,
    #[serde(default)]
    pub volume: Option<f64>,
    #[serde(default)]
    pub video_quality: Option<String>,
    #[serde(default)]
    pub danmaku_opacity: Option<f64>,
    #[serde(default)]
    pub danmaku_scale: Option<f64>,
    #[serde(default)]
    pub danmaku_speed: Option<f64>,
    #[serde(default)]
    pub danmaku_density: Option<String>,
    #[serde(default)]
    pub danmaku_area: Option<String>,
    #[serde(default)]
    pub download_dir: Option<String>,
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
    fn categories_cover_all_bilibili_zones() {
        let mut ids: Vec<String> = Vec::new();
        let mut tids: Vec<u32> = Vec::new();
        let mut sub_count = 0usize;
        for c in CATEGORIES {
            ids.push(c.id.to_string());
            assert!(matches!(c.kind, "popular" | "ranking"), "unexpected kind for {}", c.id);
            if c.rid != 0 {
                tids.push(c.rid);
            }
            for s in c.subs {
                ids.push(s.id.to_string());
                tids.push(s.tid);
                sub_count += 1;
            }
        }
        // 21 个主分区 + 128 个二级分区 + 热门 / 全站排行
        assert_eq!(CATEGORIES.len(), 23);
        assert_eq!(CATEGORIES.iter().filter(|c| !c.subs.is_empty()).count(), 21);
        assert_eq!(sub_count, 128);
        assert_eq!(ids.len(), 151);
        let mut uniq_ids = ids.clone();
        uniq_ids.sort();
        uniq_ids.dedup();
        assert_eq!(uniq_ids.len(), ids.len(), "分类 id 必须唯一");
        let mut uniq_tids = tids.clone();
        uniq_tids.sort_unstable();
        uniq_tids.dedup();
        assert_eq!(uniq_tids.len(), tids.len(), "分区 tid 必须唯一");
        assert!(!tids.contains(&165), "下线的广告分区(165)不应出现");
        // 所有二级分区 id 必须是 sub-<tid> 形式
        for c in CATEGORIES {
            for s in c.subs {
                assert_eq!(s.id, format!("sub-{}", s.tid));
            }
        }
    }

    #[test]
    fn category_lookup_handles_main_and_sub_zones() {
        let game = category_info("game").unwrap();
        assert_eq!((game.rid, game.kind.as_ref()), (4, "ranking"));
        assert_eq!(game.group_rid, 4);

        let all = category_info("all").unwrap();
        assert_eq!((all.rid, all.group_rid), (0, 0));

        let popular = category_info("popular").unwrap();
        assert_eq!(popular.kind, "popular");

        let mad = category_info("sub-24").unwrap();
        assert_eq!((mad.label, mad.rid, mad.kind.as_ref()), ("MAD·AMV", 24, "zone"));
        assert_eq!((mad.group_rid, mad.parent_label), (1, "动画"));
        assert!(mad.blurb.contains("动画"));

        let bangumi = category_info("bangumi").unwrap();
        assert_eq!(bangumi.rid, 13);
        assert!(category_info("nope").is_none());

        let groups = category_groups();
        assert_eq!(groups.len(), 23);
        let total_subs: usize = groups.iter().map(|g| g.subs.len()).sum();
        assert_eq!(total_subs, 128);
        let animation = groups.iter().find(|g| g.id == "animation").unwrap();
        assert!(animation.subs.iter().any(|s| s.id == "sub-24" && s.tid == 24));
    }

    #[test]
    fn public_settings_masks_sessdata() {
        let s = Settings { sessdata: "abcdef1234567890".into(), ..Settings::default() };
        let p = PublicSettings::from(&s);
        assert!(p.sessdata_set);
        assert_eq!(p.sessdata_tail, "567890");
        assert!(!serde_json::to_string(&p).unwrap().contains("abcdef"));
    }

    #[test]
    fn quality_presets_map_to_qn_and_back() {
        assert_eq!(parse_quality_pref("auto"), Some(80));
        assert_eq!(parse_quality_pref(""), Some(80));
        assert_eq!(parse_quality_pref("1080P"), Some(80));
        assert_eq!(parse_quality_pref("720"), Some(64));
        assert_eq!(parse_quality_pref("480p"), Some(32));
        assert_eq!(parse_quality_pref("360"), Some(16));
        // 扩展档位：高码率 / 60帧 / 4K / HDR / 杜比视界 / 8K
        assert_eq!(parse_quality_pref("1080p+"), Some(112));
        assert_eq!(parse_quality_pref("qn116"), Some(116));
        assert_eq!(parse_quality_pref("4K"), Some(120));
        assert_eq!(parse_quality_pref("HDR"), Some(125));
        assert_eq!(parse_quality_pref("dolby"), Some(126));
        assert_eq!(parse_quality_pref("8k"), Some(127));
        assert_eq!(parse_quality_pref("999"), None);
        assert_eq!(parse_quality_pref("nope"), None);
        assert_eq!(quality_pref_for_qn(16), "360");
        assert_eq!(quality_pref_for_qn(80), "1080");
        assert_eq!(quality_pref_for_qn(125), "qn125");
        assert_eq!(quality_slug_for_qn(64), Some("720"));
        assert_eq!(quality_slug_for_qn(112), Some("1080"));
        assert_eq!(quality_slug_for_qn(999), None);
        // 旧版 state.json 缺少新字段时用安全默认值补齐
        let s: Settings = serde_json::from_str(r#"{"sessdata":"x","stage_quality":"high"}"#).unwrap();
        assert!(s.stage_glow, "旧 state.json 缺少 stage_glow 时默认开启炫光");
        assert_eq!(s.video_quality, "auto");
        assert!((s.danmaku_opacity - 0.85).abs() < 1e-9);
        assert_eq!(s.danmaku_density, "normal");
        assert_eq!(s.danmaku_area, "full");
        assert_eq!(s.download_dir, "");
    }
}