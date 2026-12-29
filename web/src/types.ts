// 与 Rust 端 src/protocol.rs 一一对应的共享模型。
export interface VideoCard {
  bvid: string;
  aid: number;
  cid?: number | null;
  title: string;
  desc: string;
  pic: string;
  author: string;
  author_face: string;
  mid: number;
  duration: number;
  pubdate: number;
  tid: number;
  tname: string;
  view: number;
  danmaku: number;
  like: number;
  reply: number;
  favorite: number;
  coin: number;
  share: number;
  rcmd_reason: string;
  score: number;
}

export interface FeedResponse {
  category: string;
  kind: string;
  label: string;
  blurb: string;
  items: VideoCard[];
  fetched_at: number;
  source: string;
  note?: string | null;
}

export interface SearchResponse {
  keyword: string;
  page: number;
  pages: number;
  total: number;
  items: VideoCard[];
}

export interface VideoPage {
  cid: number;
  page: number;
  part: string;
  duration: number;
}

export interface VideoDetail {
  video: VideoCard;
  cid: number;
  pages: VideoPage[];
  desc: string;
  tags: string[];
  fetched_at: number;
}

/** 单个清晰度档位（与 Rust `QualityOption` 对应）：包含当前账号是否可播/可下与 HDR 等徽标。 */
export interface QualityOption {
  qn: number;
  label: string;
  short: string;
  description: string;
  format_label: string;
  superscript: string;
  codecs: string[];
  hdr: boolean;
  dolby_vision: boolean;
  eight_k: boolean;
  playable: boolean;
  downloadable: boolean;
  needs_merge: boolean;
  /** DASH 音视频齐备，检测到 ffmpeg 时可后台合流成 MP4 直接播放 */
  merge_playable?: boolean;
  note: string;
  tags: string[];
}

/** 后台合流播放任务进度（/api/play?merge=1 进行中返回，或 GET /api/merge/<id> 查询）。 */
export interface MergeProgress {
  id: string;
  /** preparing / streaming / merging / done / error */
  status: string;
  phase: string;
  progress: number;
  error: string;
  quality: number;
  quality_label: string;
  downloaded: number;
  total: number;
  speed: number;
}

export interface PlayInfo {
  bvid: string;
  cid: number;
  quality: number;
  quality_label: string;
  format: string;
  duration: number;
  urls: string[];
  segments: number[];
  size: number;
  accept_quality: number[];
  accept_description: string[];
  logged_in: boolean;
  qualities?: QualityOption[];
  hdr?: boolean;
  dolby_vision?: boolean;
  dolby_audio?: boolean;
  support_tags?: string[];
  /** urls 是否指向后台合流出的本地 MP4（/api/merged/<id>.mp4） */
  merged?: boolean;
  /** 合流尚未完成时的进度；完成后缺省 */
  merge?: MergeProgress;
  /** DASH 实时混流：成片未缓存时下发 MSE fMP4 流地址与 MIME，前端可边下边播 */
  live?: LiveStreamInfo;
}

/** DASH 实时混流（MSE fMP4）播放信息。 */
export interface LiveStreamInfo {
  id: string;
  /** /api/live/<id>.mp4（chunked，随 ffmpeg 输出持续增长） */
  url: string;
  /** MSE SourceBuffer MIME，如 video/mp4; codecs="avc1.64001f,mp4a.40.2" */
  mime: string;
  duration: number;
  quality: number;
  quality_label: string;
}

export type DownloadStatus = "queued" | "resolving" | "downloading" | "merging" | "done" | "error" | "canceled";

export interface DownloadJob {
  id: string;
  bvid: string;
  cid: number;
  title: string;
  author: string;
  cover: string;
  qn: number;
  quality_label: string;
  status: DownloadStatus;
  phase: string;
  progress: number;
  downloaded: number;
  total: number;
  speed: number;
  file_name: string;
  file_path: string;
  error: string;
  note: string;
  auto: boolean;
  needs_merge: boolean;
  hdr: boolean;
  dolby_vision: boolean;
  created_at: number;
  updated_at: number;
}

export interface DownloadsResponse {
  items: DownloadJob[];
  dir: string;
  ffmpeg: boolean;
  active: number;
}

export interface DownloadRequest {
  bvid: string;
  cid?: number;
  title?: string;
  author?: string;
  cover?: string;
  quality?: string;
  qn?: number;
}

export interface CommentItem {
  id: number;
  author: string;
  avatar: string;
  message: string;
  like: number;
  ctime: number;
  is_up: boolean;
}

export interface CommentsResponse {
  total: number;
  items: CommentItem[];
}

export interface RelatedResponse {
  items: VideoCard[];
}

export interface AccountInfo {
  logged_in: boolean;
  uname: string;
  mid: number;
  face: string;
  level: number;
}

export interface PublicSettings {
  sessdata_set: boolean;
  sessdata_tail: string;
  stage_quality: string;
  /** 3D 舞台炫光（Bloom 辉光后处理 + 银幕 / 小电视背后光晕）；关闭后画面更干净、更省 GPU。 */
  stage_glow: boolean;
  auto_rotate: boolean;
  danmaku: boolean;
  volume: number;
  video_quality: string;
  danmaku_opacity: number;
  danmaku_scale: number;
  danmaku_speed: number;
  danmaku_density: string;
  danmaku_area: string;
  download_dir: string;
}

/** 视频清晰度偏好（与 Rust 端 parse_quality_pref 对应；auto 由 B 站返回当前可得的最高档；扩展档位用 qn<数字> 保存）。 */
export const VIDEO_QUALITIES = ["auto", "1080", "720", "480", "360"] as const;
export type VideoQualityPref = string;

export function normalizeQualityPref(raw: string | undefined | null): VideoQualityPref {
  const v = String(raw ?? "").trim().toLowerCase();
  if (v === "1080" || v === "1080p") return "1080";
  if (v === "720" || v === "720p") return "720";
  if (v === "480" || v === "480p") return "480";
  if (v === "360" || v === "360p") return "360";
  if (v === "1080p+" || v === "1080plus" || v === "112") return "qn112";
  if (v === "1080p60" || v === "60fps" || v === "116") return "qn116";
  if (v === "4k" || v === "120") return "qn120";
  if (v === "hdr" || v === "125") return "qn125";
  if (v === "dolby" || v === "dolbyvision" || v === "126") return "qn126";
  if (v === "8k" || v === "127") return "qn127";
  if (/^qn(16|32|64|80|112|116|120|125|126|127)$/.test(v)) return v;
  return "auto";
}

/** 设置页 5 档快捷按钮：扩展清晰度偏好（qn125 等）映射到「1080」高亮，不丢失真实偏好。 */
export function qualitySlugForQn(qn: number): VideoQualityPref | null {
  if (qn === 80 || qn === 112 || qn === 116 || qn === 120 || qn === 125 || qn === 126 || qn === 127) return "1080";
  if (qn === 64) return "720";
  if (qn === 32) return "480";
  if (qn === 16) return "360";
  return null;
}

/** qn → 设置中保存的清晰度偏好。 */
export function qualityPrefForQn(qn: number): string {
  if (qn === 16) return "360";
  if (qn === 32) return "480";
  if (qn === 64) return "720";
  if (qn === 80) return "1080";
  return `qn${qn}`;
}

/** qn → 清晰的短标签（用于下载任务名与徽标）。 */
export function qualityShortForQn(qn: number): string {
  const map: Record<number, string> = {
    16: "360P",
    32: "480P",
    64: "720P",
    80: "1080P",
    112: "1080P+",
    116: "1080P60",
    120: "4K",
    125: "HDR",
    126: "杜比视界",
    127: "8K",
  };
  return map[qn] ?? `qn${qn}`;
}

export function formatBytes(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0 B";
  if (n >= 1024 * 1024 * 1024) return (n / (1024 * 1024 * 1024)).toFixed(2) + " GB";
  if (n >= 1024 * 1024) return (n / (1024 * 1024)).toFixed(1) + " MB";
  if (n >= 1024) return (n / 1024).toFixed(0) + " KB";
  return `${Math.round(n)} B`;
}

export function formatSpeed(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "";
  return formatBytes(bps) + "/s";
}

export type DanmakuDensity = "sparse" | "normal" | "dense";
export type DanmakuArea = "full" | "half";

export interface DanmakuSettings {
  opacity: number;
  scale: number;
  speed: number;
  density: DanmakuDensity;
  area: DanmakuArea;
}

export const DANMAKU_OPACITY_OPTIONS = [0.5, 0.7, 0.85, 1.0] as const;
export const DANMAKU_SCALE_OPTIONS = [0.8, 1.0, 1.25, 1.5] as const;
export const DANMAKU_SPEED_OPTIONS = [0.7, 1.0, 1.4] as const;
export const DANMAKU_DENSITY_OPTIONS: { value: DanmakuDensity; label: string }[] = [
  { value: "sparse", label: "稀疏" },
  { value: "normal", label: "标准" },
  { value: "dense", label: "密集" },
];
export const DANMAKU_AREA_OPTIONS: { value: DanmakuArea; label: string }[] = [
  { value: "full", label: "全屏" },
  { value: "half", label: "上半屏" },
];

export function normalizeDanmakuSettings(s: Partial<DanmakuSettings>): DanmakuSettings {
  const num = (v: unknown, min: number, max: number, def: number) => {
    const n = typeof v === "number" ? v : Number(v);
    return Number.isFinite(n) ? Math.min(max, Math.max(min, n)) : def;
  };
  return {
    opacity: num(s.opacity, 0.3, 1.0, 0.85),
    scale: num(s.scale, 0.7, 1.6, 1.0),
    speed: num(s.speed, 0.5, 2.0, 1.0),
    density: s.density === "sparse" || s.density === "dense" ? s.density : "normal",
    area: s.area === "half" ? "half" : "full",
  };
}

export interface HistoryItem {
  video: VideoCard;
  progress: number;
  duration: number;
  watched_at: number;
}

export interface StateSnapshot {
  favorites: VideoCard[];
  history: HistoryItem[];
  settings: PublicSettings;
  account: AccountInfo;
  data_dir: string;
  version: string;
}

export interface SettingsPatch {
  sessdata?: string;
  stage_quality?: string;
  stage_glow?: boolean;
  auto_rotate?: boolean;
  danmaku?: boolean;
  volume?: number;
  video_quality?: string;
  danmaku_opacity?: number;
  danmaku_scale?: number;
  danmaku_speed?: number;
  danmaku_density?: string;
  danmaku_area?: string;
  download_dir?: string;
}

export interface SubCategory {
  id: string;
  label: string;
  tid: number;
  blurb: string;
}

export interface CategoryGroup {
  id: string;
  label: string;
  rid: number;
  kind: string;
  blurb: string;
  icon: string;
  subs: SubCategory[];
}

/**
 * 分区树兜底（本地 /api/categories 不可用时使用，只含 23 个主入口）。
 * 正常情况下启动时从 Rust 端 /api/categories 拉取完整的 21 主分区 + 128 二级分区。
 */
export const FALLBACK_GROUPS: CategoryGroup[] = [
  { id: "popular", label: "热门", rid: 0, kind: "popular", blurb: "全站正在流行", icon: "flame", subs: [] },
  { id: "all", label: "全站排行", rid: 0, kind: "ranking", blurb: "全站综合榜", icon: "star", subs: [] },
  { id: "animation", label: "动画", rid: 1, kind: "ranking", blurb: "手书 · MAD · 动漫杂谈", icon: "film", subs: [] },
  { id: "bangumi", label: "番剧", rid: 13, kind: "ranking", blurb: "新番 · 完结动画 · 官方延伸", icon: "playSquare", subs: [] },
  { id: "guochuang", label: "国创", rid: 167, kind: "ranking", blurb: "国产动画 · 原创 · 布袋戏", icon: "sparkle", subs: [] },
  { id: "music", label: "音乐", rid: 3, kind: "ranking", blurb: "原创 · 翻唱 · 演奏", icon: "music", subs: [] },
  { id: "dance", label: "舞蹈", rid: 129, kind: "ranking", blurb: "宅舞 · 街舞 · 国风", icon: "musicNote", subs: [] },
  { id: "game", label: "游戏", rid: 4, kind: "ranking", blurb: "实况 · 电竞 · 手游", icon: "rocket", subs: [] },
  { id: "knowledge", label: "知识", rid: 36, kind: "ranking", blurb: "科普 · 历史 · 财经", icon: "lightbulb", subs: [] },
  { id: "digital", label: "科技", rid: 188, kind: "ranking", blurb: "数码 · 软件 · 计算机", icon: "cpu", subs: [] },
  { id: "sports", label: "运动", rid: 234, kind: "ranking", blurb: "篮球 · 足球 · 健身", icon: "award", subs: [] },
  { id: "car", label: "汽车", rid: 223, kind: "ranking", blurb: "新车 · 评测 · 改装", icon: "truck", subs: [] },
  { id: "life", label: "生活", rid: 160, kind: "ranking", blurb: "搞笑 · 日常 · 手工", icon: "sun", subs: [] },
  { id: "food", label: "美食", rid: 211, kind: "ranking", blurb: "制作 · 探店 · 测评", icon: "coffee", subs: [] },
  { id: "animal", label: "动物圈", rid: 217, kind: "ranking", blurb: "喵星人 · 汪星人 · 野生动物", icon: "heart", subs: [] },
  { id: "kichiku", label: "鬼畜", rid: 119, kind: "ranking", blurb: "鬼畜调教 · 音MAD · 剧场", icon: "zap", subs: [] },
  { id: "fashion", label: "时尚", rid: 155, kind: "ranking", blurb: "美妆 · 穿搭 · 潮流", icon: "palette", subs: [] },
  { id: "information", label: "资讯", rid: 202, kind: "ranking", blurb: "热点 · 环球 · 社会", icon: "globe", subs: [] },
  { id: "ent", label: "娱乐", rid: 5, kind: "ranking", blurb: "综艺 · 明星 · 娱乐杂谈", icon: "smile", subs: [] },
  { id: "film", label: "影视", rid: 181, kind: "ranking", blurb: "影视杂谈 · 剪辑 · 整活", icon: "video", subs: [] },
  { id: "documentary", label: "纪录片", rid: 177, kind: "ranking", blurb: "人文 · 自然 · 军事", icon: "book", subs: [] },
  { id: "movie", label: "电影", rid: 23, kind: "ranking", blurb: "华语 · 欧美 · 日本电影", icon: "film", subs: [] },
  { id: "tv", label: "电视剧", rid: 11, kind: "ranking", blurb: "国产剧 · 海外剧", icon: "monitor", subs: [] },
];

let groups: CategoryGroup[] = FALLBACK_GROUPS;
const categoryIndex = new Map<string, { group: CategoryGroup; sub?: SubCategory }>();

function rebuildCategoryIndex() {
  categoryIndex.clear();
  for (const g of groups) {
    categoryIndex.set(g.id, { group: g });
    for (const s of g.subs ?? []) categoryIndex.set(s.id, { group: g, sub: s });
  }
}
rebuildCategoryIndex();

/** 用 /api/categories 返回的完整分区树替换兜底数据。 */
export function setCategoryGroups(next: CategoryGroup[]) {
  if (!Array.isArray(next) || next.length === 0) return;
  groups = next;
  rebuildCategoryIndex();
}

export function categoryGroups(): CategoryGroup[] {
  return groups;
}

export function isKnownCategory(id: string): boolean {
  return categoryIndex.has(id);
}

export function categoryLabel(id: string): string {
  const hit = categoryIndex.get(id);
  return hit?.sub?.label ?? hit?.group.label ?? id;
}

export function categoryBlurb(id: string): string {
  const hit = categoryIndex.get(id);
  return hit?.sub?.blurb ?? hit?.group.blurb ?? "";
}

/** 分类所属的主分区组（二级分区返回父组）。 */
export function categoryGroupOf(id: string): CategoryGroup | undefined {
  return categoryIndex.get(id)?.group;
}

export function categoryIconKey(id: string): string {
  return categoryIndex.get(id)?.group.icon ?? "compass";
}

export function subCategoryCount(groupId: string): number {
  const hit = categoryIndex.get(groupId);
  return hit?.group.subs?.length ?? 0;
}

/** 舞台播放状态（与 CPUI 的 playback 事件同构）。 */
export interface PlaybackState {
  bvid: string;
  video?: VideoCard;
  playing: boolean;
  time: number;
  duration: number;
  quality: string;
  error?: string;
  ended: boolean;
  auto_advance?: boolean;
}

export const STAGE_QUALITIES = ["high", "balanced", "low"] as const;
export type StageQuality = (typeof STAGE_QUALITIES)[number];

export function normalizeQuality(q: string): StageQuality {
  return q === "high" || q === "low" ? q : "balanced";
}

export function formatCount(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0";
  if (n >= 1e8) return (n / 1e8).toFixed(n >= 1e9 ? 0 : 1) + " 亿";
  if (n >= 1e4) return (n / 1e4).toFixed(n >= 1e5 ? 0 : 1) + " 万";
  return String(Math.round(n));
}

export function formatTime(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return "00:00";
  const s = Math.floor(sec);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = s % 60;
  const mm = String(m).padStart(2, "0");
  const sss = String(ss).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${sss}` : `${mm}:${sss}`;
}

export function formatDuration(sec: number): string {
  if (!Number.isFinite(sec) || sec <= 0) return "--:--";
  const s = Math.round(sec);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = s % 60;
  return h > 0
    ? `${h}:${String(m).padStart(2, "0")}:${String(ss).padStart(2, "0")}`
    : `${String(m).padStart(2, "0")}:${String(ss).padStart(2, "0")}`;
}

export function formatDate(ts: number): string {
  if (!ts) return "";
  const d = new Date(ts * 1000);
  const now = Date.now();
  const diff = now - d.getTime();
  if (diff >= 0 && diff < 60_000) return "刚刚";
  if (diff >= 0 && diff < 3_600_000) return `${Math.floor(diff / 60_000)} 分钟前`;
  if (diff >= 0 && diff < 86_400_000) return `${Math.floor(diff / 3_600_000)} 小时前`;
  if (diff >= 0 && diff < 7 * 86_400_000) return `${Math.floor(diff / 86_400_000)} 天前`;
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

export function escapeHtml(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export function truncate(s: string, n: number): string {
  const chars = Array.from(s);
  return chars.length > n ? chars.slice(0, n).join("") + "…" : s;
}