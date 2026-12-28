import type { CommentItem, DanmakuSettings } from "./types";
import { normalizeDanmakuSettings } from "./types";
import { clamp } from "./three/common";

interface Seed {
  text: string;
  color: string;
}

const FALLBACK_SEEDS: Seed[] = [
  { text: "前排围观！", color: "#ffffff" },
  { text: "这 3D 放映厅也太顶了", color: "#ffc2d8" },
  { text: "曲面巨幕 yyds", color: "#9fe8ff" },
  { text: "高清 720P 好流畅", color: "#ffffff" },
  { text: "UP 主加油！", color: "#ffe08a" },
  { text: "弹幕护体", color: "#ffffff" },
  { text: "星轨画廊转场太丝滑了", color: "#d9c7ff" },
  { text: "三连走起", color: "#ffc2d8" },
  { text: "这个光柱好有氛围", color: "#9fe8ff" },
  { text: "双厨狂喜", color: "#ffffff" },
];

function shuffle<T>(arr: T[]): T[] {
  const a = arr.slice();
  for (let i = a.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [a[i], a[j]] = [a[j], a[i]];
  }
  return a;
}

/** 把 B 站评论转成大屏飘过的弹幕层（DOM 叠加在 3D 银幕前方）。 */
export class DanmakuController {
  private layer: HTMLElement;
  private seeds: Seed[] = FALLBACK_SEEDS.slice();
  private enabled = true;
  private playing = false;
  private spawnTimer = 0.3;
  private cursor = 0;
  private lane = 0;
  private lanes = 9;
  private active = new Map<HTMLElement, number>();
  private cfg: DanmakuSettings = normalizeDanmakuSettings({});

  constructor(layer: HTMLElement) {
    this.layer = layer;
    this.applyCssVars();
  }

  /** 应用弹幕外观/节奏配置（不透明度、字号、速度、密度、显示区域），即时生效。 */
  configure(next: Partial<DanmakuSettings>) {
    const prev = this.cfg;
    const merged = normalizeDanmakuSettings({ ...prev, ...next });
    this.cfg = merged;
    this.applyCssVars();
    const layoutChanged =
      prev.scale !== merged.scale ||
      prev.speed !== merged.speed ||
      prev.area !== merged.area ||
      prev.density !== merged.density;
    if (layoutChanged) {
      this.clear();
      this.lane = 0;
      this.spawnTimer = Math.min(this.spawnTimer, 0.2);
    }
    if (prev.density !== merged.density) {
      const cap = this.maxActive();
      while (this.active.size > cap) {
        const first = this.active.keys().next().value as HTMLElement | undefined;
        if (!first) break;
        first.remove();
        this.active.delete(first);
      }
    }
  }

  getConfig(): DanmakuSettings {
    return { ...this.cfg };
  }

  private applyCssVars() {
    this.layer.style.setProperty("--dm-opacity", String(this.cfg.opacity));
    this.layer.classList.toggle("half-area", this.cfg.area === "half");
  }

  private maxActive(): number {
    return this.cfg.density === "sparse" ? 16 : this.cfg.density === "dense" ? 40 : 28;
  }

  private baseInterval(): number {
    return this.cfg.density === "sparse" ? 0.68 : this.cfg.density === "dense" ? 0.26 : 0.44;
  }

  setEnabled(on: boolean) {
    this.enabled = on;
    this.layer.classList.toggle("disabled", !on);
    if (!on) this.clear();
  }

  isEnabled(): boolean {
    return this.enabled;
  }

  setComments(comments: CommentItem[]) {
    const cleaned: Seed[] = [];
    const colors = ["#ffffff", "#ffffff", "#ffffff", "#ffffff", "#ffc2d8", "#9fe8ff", "#ffe08a", "#d9c7ff"];
    for (const c of comments) {
      const text = c.message.replace(/\s+/g, " ").trim();
      if (!text) continue;
      const chars = Array.from(text);
      if (chars.length < 2) continue;
      const short = chars.length > 30 ? chars.slice(0, 30).join("") + "…" : text;
      cleaned.push({ text: short, color: colors[Math.floor(Math.random() * colors.length)] });
      if (cleaned.length >= 26) break;
    }
    this.seeds = cleaned.length >= 6 ? shuffle(cleaned) : shuffle(cleaned.concat(FALLBACK_SEEDS));
    this.cursor = 0;
    this.lane = 0;
  }

  useFallback() {
    this.seeds = shuffle(FALLBACK_SEEDS);
    this.cursor = 0;
  }

  setPlaying(playing: boolean) {
    if (this.playing === playing) return;
    this.playing = playing;
    this.layer.classList.toggle("paused", !playing);
  }

  clear() {
    this.layer.innerHTML = "";
    this.active.clear();
  }

  /** 由主循环每帧调用（dt 秒）。 */
  tick(dt: number) {
    const now = performance.now();
    for (const [el, expire] of this.active) {
      if (now > expire) {
        el.remove();
        this.active.delete(el);
      }
    }
    if (!this.enabled || !this.playing) return;
    this.spawnTimer -= dt;
    if (this.spawnTimer > 0) return;
    this.spawn();
    this.spawnTimer = this.baseInterval() + Math.random() * this.baseInterval() * 0.9;
  }

  private spawn() {
    if (this.seeds.length === 0) {
      this.seeds = FALLBACK_SEEDS.slice();
    }
    const seed = this.seeds[this.cursor % this.seeds.length];
    this.cursor += 1;
    const el = document.createElement("span");
    el.className = "danmaku-item";
    el.textContent = seed.text;
    el.style.color = seed.color;
    const w = this.layer.clientWidth || window.innerWidth;
    this.layer.style.setProperty("--layer-w", `${w}px`);
    const baseScale = clamp(w / 1120, 0.8, 1.14);
    el.style.fontSize = `${((17 + Math.random() * 3.2) * baseScale * this.cfg.scale).toFixed(1)}px`;
    // 显示区域：full 占满弹幕层 9 条泳道；half 只占上半屏 5 条泳道
    const lanes = this.cfg.area === "half" ? 5 : 9;
    this.lanes = lanes;
    const laneH = (this.cfg.area === "half" ? 50 : 100) / lanes;
    // 固定按泳道轮流投放，避免同一泳道内追尾重叠
    const lane = this.lane % lanes;
    this.lane = (this.lane + 1) % lanes;
    el.style.top = `${(lane * laneH + laneH * 0.18).toFixed(2)}%`;
    this.layer.appendChild(el);
    const itemW = el.offsetWidth || 160;
    // 同一速度（只保留极小扰动），后来的弹幕不会追上前一条；速度倍率越大滚动越快
    const speed = w * (0.116 + Math.random() * 0.004) * this.cfg.speed;
    const duration = (w + itemW) / speed;
    el.style.animationDuration = `${duration.toFixed(2)}s`;
    const expire = performance.now() + duration * 1000 + 600;
    this.active.set(el, expire);
    el.addEventListener(
      "animationend",
      () => {
        el.remove();
        this.active.delete(el);
      },
      { once: true },
    );
    // 控制同屏数量，避免 DOM 无限增长
    const cap = this.maxActive();
    while (this.active.size > cap) {
      const first = this.active.keys().next().value as HTMLElement | undefined;
      if (!first) break;
      first.remove();
      this.active.delete(first);
    }
  }
}