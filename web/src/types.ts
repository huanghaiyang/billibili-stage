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
  auto_rotate: boolean;
  danmaku: boolean;
  volume: number;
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
  auto_rotate?: boolean;
  danmaku?: boolean;
  volume?: number;
}

export interface CategoryInfo {
  id: string;
  label: string;
  blurb: string;
}

export const CATEGORIES: CategoryInfo[] = [
  { id: "popular", label: "热门", blurb: "全站正在流行" },
  { id: "all", label: "全站排行", blurb: "全站综合榜" },
  { id: "animation", label: "动画", blurb: "番剧与手书" },
  { id: "music", label: "音乐", blurb: "原创与翻唱" },
  { id: "game", label: "游戏", blurb: "实况与攻略" },
  { id: "knowledge", label: "知识", blurb: "社科 · 科普" },
  { id: "digital", label: "数码", blurb: "硬件与评测" },
  { id: "film", label: "影视", blurb: "剪辑与解说" },
  { id: "food", label: "美食", blurb: "探店与料理" },
];

export function categoryLabel(id: string): string {
  return CATEGORIES.find((c) => c.id === id)?.label ?? id;
}

export function categoryBlurb(id: string): string {
  return CATEGORIES.find((c) => c.id === id)?.blurb ?? "";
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