import { icon } from "../icons";
import {
  categoryBlurb,
  categoryLabel,
  escapeHtml,
  formatCount,
  formatDuration,
  truncate,
  type PlaybackState,
  type VideoCard,
} from "../types";

function metaItem(svg: string, text: string, cls = ""): string {
  return `<span class="meta-item ${cls}">${icon(svg, 14)}<span>${escapeHtml(text)}</span></span>`;
}

// ---------------------------------------------------------------------------
// 发现 3D · 星轨画廊叠加层
// ---------------------------------------------------------------------------

export interface ExploreOverlayCallbacks {
  onOpen: () => void;
  onPrev: () => void;
  onNext: () => void;
  onSelect: (index: number) => void;
  onRefresh: () => void;
  onRetry: () => void;
}

export class ExploreOverlay {
  readonly root: HTMLElement;
  private items: VideoCard[] = [];
  private selected = 0;
  private catLabel = "热门";
  private catId = "popular";
  private loading = true;
  private error = "";
  private empty = "";
  private infoEl!: HTMLElement;
  private titleEl!: HTMLElement;
  private metaEl!: HTMLElement;
  private indexEl!: HTMLElement;
  private totalEl!: HTMLElement;
  private chipEl!: HTMLElement;
  private dotsEl!: HTMLElement;
  private loadingEl!: HTMLElement;
  private errorEl!: HTMLElement;
  private errorTitleEl!: HTMLElement;
  private errorMsgEl!: HTMLElement;
  private topCatEl!: HTMLElement;
  private hintEl!: HTMLElement;

  constructor(container: HTMLElement, private readonly cb: ExploreOverlayCallbacks) {
    this.root = document.createElement("div");
    this.root.className = "ov ov-explore";
    this.root.innerHTML = `
      <div class="ex-top">
        <div class="ex-top-left">
          <div class="glass-chip strong"><span class="live-dot pink"></span><span id="ex-cat">热门</span><span class="chip-sep"></span><span class="dim">3D 星轨画廊</span></div>
          <div class="ex-hint" id="ex-hint">${icon("compass", 14)} 拖动旋转星轨 · 滚轮 / ← → 切换 · 点击中央卡片进入 3D 放映厅</div>
        </div>
        <div class="ex-top-right">
          <div class="glass-chip subtle"><span class="live-dot cyan"></span>Three.js · WebGL2</div>
        </div>
      </div>
      <div class="ex-loading center-card" id="ex-loading">
        <div class="spinner"></div>
        <div class="center-text"><b>正在连接星轨…</b><span>从 B 站拉取热门视频，加载 3D 封面卡片</span></div>
      </div>
      <div class="ex-error center-card error-card" id="ex-error" hidden>
        <div class="err-badge">!</div>
        <div class="center-text"><b id="ex-error-title">星轨画廊加载失败</b><span id="ex-error-msg">网络异常</span></div>
        <div class="center-actions">
          <button class="btn btn-primary btn-sm" data-act="retry">${icon("refresh", 15)} 重新加载</button>
        </div>
      </div>
      <div class="ex-bottom" id="ex-bottom">
        <div class="ex-info" id="ex-info">
          <div class="ex-index"><span id="ex-index" class="num">01</span><span class="slash">/</span><span id="ex-total" class="total">00</span><span class="mini-tag" id="ex-chip">热门</span></div>
          <h2 class="ex-title" id="ex-title">正在加载推荐…</h2>
          <div class="ex-meta" id="ex-meta"></div>
          <div class="ex-actions">
            <button class="btn btn-primary btn-lg" data-act="open">${icon("play", 18)} 进入 3D 放映厅 <kbd>Enter</kbd></button>
            <button class="btn btn-glass btn-lg" data-act="refresh">${icon("refresh", 16)} 换一批</button>
          </div>
        </div>
        <div class="ex-ctrl">
          <div class="ex-arrows">
            <button class="round-btn" data-act="prev" title="上一张（←）" aria-label="上一张">${icon("chevronLeft", 22)}</button>
            <button class="round-btn" data-act="next" title="下一张（→）" aria-label="下一张">${icon("chevronRight", 22)}</button>
          </div>
          <div class="ex-dots" id="ex-dots" role="tablist" aria-label="星轨卡片"></div>
        </div>
      </div>
    `;
    container.appendChild(this.root);
    this.infoEl = this.q("#ex-info");
    this.titleEl = this.q("#ex-title");
    this.metaEl = this.q("#ex-meta");
    this.indexEl = this.q("#ex-index");
    this.totalEl = this.q("#ex-total");
    this.chipEl = this.q("#ex-chip");
    this.dotsEl = this.q("#ex-dots");
    this.loadingEl = this.q("#ex-loading");
    this.errorEl = this.q("#ex-error");
    this.errorTitleEl = this.q("#ex-error-title");
    this.errorMsgEl = this.q("#ex-error-msg");
    this.topCatEl = this.q("#ex-cat");
    this.hintEl = this.q("#ex-hint");

    this.root.addEventListener("click", (ev) => {
      const target = ev.target as HTMLElement;
      const dot = target.closest<HTMLElement>("[data-dot]");
      if (dot) {
        const idx = Number(dot.dataset.dot);
        if (Number.isFinite(idx)) this.cb.onSelect(idx);
        return;
      }
      const btn = target.closest<HTMLElement>("[data-act]");
      if (!btn) return;
      const act = btn.dataset.act;
      if (act === "open") this.cb.onOpen();
      else if (act === "prev") this.cb.onPrev();
      else if (act === "next") this.cb.onNext();
      else if (act === "refresh") this.cb.onRefresh();
      else if (act === "retry") this.cb.onRetry();
    });
  }

  private q<T extends HTMLElement>(sel: string): T {
    return this.root.querySelector(sel) as T;
  }

  setVisible(visible: boolean) {
    this.root.hidden = !visible;
    this.root.classList.toggle("is-active", visible);
  }

  setCategory(category: string) {
    this.catId = category;
    this.catLabel = categoryLabel(category);
    this.topCatEl.textContent = this.catLabel;
    this.chipEl.textContent = this.catLabel;
    const blurb = categoryBlurb(category);
    this.hintEl.innerHTML = `${icon("compass", 14)} ${escapeHtml(blurb)} · 拖动旋转星轨 · 滚轮 / ← → 切换 · 点击中央卡片进入放映厅`;
  }

  setLoading(loading: boolean) {
    this.loading = loading;
    if (loading) {
      this.error = "";
      this.empty = "";
    }
    this.syncState();
  }

  setError(error: string) {
    this.error = error || "未知错误";
    this.empty = "";
    this.loading = false;
    this.errorTitleEl.textContent = "星轨画廊加载失败";
    this.errorMsgEl.textContent = truncate(this.error, 90);
    this.syncState();
  }

  /** 分区接口正常返回但没有任何视频时的空态（区别于网络错误）。 */
  setEmpty(message: string) {
    this.empty = message || "该分区暂时没有可展示的视频";
    this.error = "";
    this.loading = false;
    this.errorTitleEl.textContent = "这个分区暂时没有视频";
    this.errorMsgEl.textContent = truncate(this.empty, 90);
    this.syncState();
  }

  setItems(items: VideoCard[], selected = 0) {
    this.items = items;
    this.selected = selected;
    this.loading = false;
    this.error = "";
    this.empty = "";
    this.totalEl.textContent = String(items.length).padStart(2, "0");
    this.dotsEl.innerHTML = items
      .map(
        (_, i) =>
          `<button class="ex-dot" data-dot="${i}" role="tab" aria-label="第 ${i + 1} 张卡片" title="${i + 1}"></button>`,
      )
      .join("");
    this.syncState();
    this.setFocus(this.selected, this.items[this.selected] ?? null);
  }

  setFocus(index: number, item: VideoCard | null) {
    this.selected = index;
    const total = this.items.length;
    if (total === 0 || !item) {
      this.infoEl.classList.add("empty");
      return;
    }
    this.infoEl.classList.remove("empty");
    this.indexEl.textContent = String(index + 1).padStart(2, "0");
    this.totalEl.textContent = String(total).padStart(2, "0");
    this.titleEl.textContent = item.title;
    const meta: string[] = [];
    if (item.author) meta.push(metaItem("tv", item.author, "up"));
    meta.push(metaItem("play", `${formatCount(item.view)} 播放`));
    if (item.danmaku > 0) meta.push(metaItem("film", `${formatCount(item.danmaku)} 弹幕`));
    if (item.duration > 0) meta.push(metaItem("clock", formatDuration(item.duration)));
    if (item.tname) meta.push(`<span class="tag-chip">${escapeHtml(item.tname)}</span>`);
    if (item.rcmd_reason && item.rcmd_reason.length <= 16 && item.rcmd_reason !== item.tname) {
      meta.push(`<span class="tag-chip accent">${escapeHtml(item.rcmd_reason)}</span>`);
    }
    this.metaEl.innerHTML = meta.join("");
    this.dotsEl.querySelectorAll<HTMLElement>(".ex-dot").forEach((el, i) => {
      el.classList.toggle("active", i === index);
      el.setAttribute("aria-selected", i === index ? "true" : "false");
    });
    // 重新触发切换动画
    this.infoEl.classList.remove("swap");
    void this.infoEl.offsetWidth;
    this.infoEl.classList.add("swap");
  }

  private syncState() {
    const ready = !this.loading && !this.error && !this.empty && this.items.length > 0;
    const showCard = !this.loading && (!!this.error || !!this.empty);
    this.loadingEl.hidden = !this.loading;
    this.errorEl.hidden = !showCard;
    this.errorEl.classList.toggle("empty-card", !!this.empty && !this.error);
    this.infoEl.classList.toggle("hidden", !ready);
    this.dotsEl.classList.toggle("hidden", !ready);
    this.root.classList.toggle("ready", ready);
  }
}

// ---------------------------------------------------------------------------
// 3D 放映厅叠加层
// ---------------------------------------------------------------------------

export interface CinemaOverlayCallbacks {
  onBack: () => void;
  onToggle: () => void;
  onSeek: (fraction: number) => void;
  onVolume: (volume: number) => void;
  onToggleMute: () => void;
  onToggleCurve: () => void;
  onToggleDanmaku: () => void;
  onToggleFavorite: () => void;
  onImmersive: () => void;
  onRetry: () => void;
  onOpenBili: () => void;
}

export class CinemaOverlay {
  readonly root: HTMLElement;
  private titleEl!: HTMLElement;
  private upEl!: HTMLElement;
  private qualityEl!: HTMLElement;
  private favBtn!: HTMLButtonElement;
  private immersiveBtn!: HTMLButtonElement;
  private loadingEl!: HTMLElement;
  private loadingTitle!: HTMLElement;
  private loadingSub!: HTMLElement;
  private errorEl!: HTMLElement;
  private errorMsgEl!: HTMLElement;
  private centerPlay!: HTMLButtonElement;
  private bufferingEl!: HTMLElement;
  private dockPlay!: HTMLButtonElement;
  private curEl!: HTMLElement;
  private durEl!: HTMLElement;
  private seekEl!: HTMLInputElement;
  private muteBtn!: HTMLButtonElement;
  private volumeEl!: HTMLInputElement;
  private curveBtn!: HTMLButtonElement;
  private danmakuBtn!: HTMLButtonElement;

  private scrubbing = false;
  private duration = 0;
  private playing = false;
  private ended = false;
  private loading = false;
  private error = "";
  private volume = 0.85;
  private muted = false;
  private curveOn = true;
  private danmakuOn = true;
  private favorite = false;
  private immersive = false;

  constructor(container: HTMLElement, private readonly cb: CinemaOverlayCallbacks) {
    this.root = document.createElement("div");
    this.root.className = "ov ov-cinema";
    this.root.hidden = true;
    this.root.innerHTML = `
      <div class="cin-top">
        <button class="btn btn-glass btn-sm" data-act="back">${icon("back", 16)} 星轨画廊</button>
        <div class="cin-title-wrap">
          <div class="cin-title" id="cin-title">3D 放映厅</div>
          <div class="cin-sub">
            <span id="cin-up">UP 主</span><span class="sep">·</span>
            <span id="cin-quality" class="quality-tag">高清 720P</span><span class="sep">·</span>
            <span>3D 曲面放映厅</span>
          </div>
        </div>
        <div class="cin-top-right">
          <button class="icon-btn glass" data-act="favorite" id="cin-fav" title="收藏 / 取消收藏" aria-label="收藏">${icon("heart", 18)}</button>
          <button class="btn btn-glass btn-sm" data-act="immersive" id="cin-immersive">${icon("expand", 15)} <span>沉浸</span></button>
        </div>
      </div>

      <div class="cin-loading center-card glass-strong" id="cin-loading">
        <div class="spinner"></div>
        <div class="center-text"><b id="cin-loading-title">正在解析 3D 视频流…</b><span id="cin-loading-sub">获取匿名 720P 播放地址 · 预热曲面巨幕</span></div>
      </div>

      <div class="cin-error center-card glass-strong error-card" id="cin-error" hidden>
        <div class="err-badge">!</div>
        <div class="center-text"><b>3D 放映厅无法播放这个视频</b><span id="cin-error-msg">未知错误</span></div>
        <div class="center-actions">
          <button class="btn btn-primary btn-sm" data-act="retry">${icon("refresh", 15)} 重试</button>
          <button class="btn btn-glass btn-sm" data-act="open-bili">${icon("external", 15)} 在 B 站网页打开</button>
        </div>
      </div>

      <button class="cin-center-play" id="cin-center-play" data-act="toggle" aria-label="播放 / 暂停">${icon("play", 38)}</button>
      <div class="cin-buffering glass-chip" id="cin-buffering" hidden><span class="spinner tiny"></span>缓冲中…</div>

      <div class="cin-dock glass-strong" id="cin-dock">
        <button class="dock-play" id="cin-dock-play" data-act="toggle" aria-label="播放 / 暂停">${icon("play", 20)}</button>
        <div class="dock-time"><span id="cin-cur">00:00</span><span class="dim">/</span><span id="cin-dur">00:00</span></div>
        <div class="timeline-wrap">
          <input type="range" id="cin-seek" class="range" min="0" max="1000" step="1" value="0" aria-label="播放进度" />
        </div>
        <div class="dock-vol">
          <button class="icon-btn" id="cin-mute" data-act="mute" aria-label="静音">${icon("volume", 18)}</button>
          <input type="range" id="cin-volume" class="range thin" min="0" max="100" step="1" value="85" aria-label="音量" />
        </div>
        <div class="dock-pills">
          <button class="pill-toggle on" id="cin-curve" data-act="curve" title="切换曲面 / 平面银幕（C）">${icon("film", 14)} <span>曲面屏</span></button>
          <button class="pill-toggle on" id="cin-danmaku" data-act="danmaku" title="开关弹幕层（D）">${icon("sparkles", 14)} <span>弹幕 开</span></button>
        </div>
      </div>
    `;
    container.appendChild(this.root);

    this.titleEl = this.q("#cin-title");
    this.upEl = this.q("#cin-up");
    this.qualityEl = this.q("#cin-quality");
    this.favBtn = this.q<HTMLButtonElement>("#cin-fav");
    this.immersiveBtn = this.q<HTMLButtonElement>("#cin-immersive");
    this.loadingEl = this.q("#cin-loading");
    this.loadingTitle = this.q("#cin-loading-title");
    this.loadingSub = this.q("#cin-loading-sub");
    this.errorEl = this.q("#cin-error");
    this.errorMsgEl = this.q("#cin-error-msg");
    this.centerPlay = this.q<HTMLButtonElement>("#cin-center-play");
    this.bufferingEl = this.q("#cin-buffering");
    this.dockPlay = this.q<HTMLButtonElement>("#cin-dock-play");
    this.curEl = this.q("#cin-cur");
    this.durEl = this.q("#cin-dur");
    this.seekEl = this.q<HTMLInputElement>("#cin-seek");
    this.muteBtn = this.q<HTMLButtonElement>("#cin-mute");
    this.volumeEl = this.q<HTMLInputElement>("#cin-volume");
    this.curveBtn = this.q<HTMLButtonElement>("#cin-curve");
    this.danmakuBtn = this.q<HTMLButtonElement>("#cin-danmaku");

    this.root.addEventListener("click", (ev) => {
      const btn = (ev.target as HTMLElement).closest<HTMLElement>("[data-act]");
      if (!btn) return;
      const act = btn.dataset.act;
      switch (act) {
        case "back":
          this.cb.onBack();
          break;
        case "toggle":
          this.cb.onToggle();
          break;
        case "mute":
          this.cb.onToggleMute();
          break;
        case "curve":
          this.cb.onToggleCurve();
          break;
        case "danmaku":
          this.cb.onToggleDanmaku();
          break;
        case "favorite":
          this.cb.onToggleFavorite();
          break;
        case "immersive":
          this.cb.onImmersive();
          break;
        case "retry":
          this.cb.onRetry();
          break;
        case "open-bili":
          this.cb.onOpenBili();
          break;
      }
    });

    // 进度条拖动
    const paintSeek = (frac: number, time: number) => {
      const f = Math.max(0, Math.min(1, frac));
      this.seekEl.value = String(Math.round(f * 1000));
      this.seekEl.style.setProperty("--p", `${(f * 100).toFixed(2)}%`);
      this.curEl.textContent = formatDuration(time);
    };
    this.seekEl.addEventListener("pointerdown", () => {
      this.scrubbing = true;
    });
    this.seekEl.addEventListener("input", () => {
      this.scrubbing = true;
      const f = Number(this.seekEl.value) / 1000;
      paintSeek(f, f * this.duration);
    });
    const commitSeek = () => {
      if (!this.scrubbing) return;
      this.scrubbing = false;
      const f = Number(this.seekEl.value) / 1000;
      this.cb.onSeek(f);
    };
    this.seekEl.addEventListener("change", commitSeek);
    window.addEventListener("pointerup", () => {
      // 若 range 的 change 尚未触发，在下一帧提交
      if (this.scrubbing) {
        window.setTimeout(() => {
          if (this.scrubbing) commitSeek();
        }, 0);
      }
    });

    // 音量
    this.volumeEl.addEventListener("input", () => {
      const v = Number(this.volumeEl.value) / 100;
      this.volumeEl.style.setProperty("--p", `${Number(this.volumeEl.value)}%`);
      this.cb.onVolume(v);
    });
  }

  private q<T extends HTMLElement>(sel: string): T {
    return this.root.querySelector(sel) as T;
  }

  setVisible(visible: boolean) {
    this.root.hidden = !visible;
    this.root.classList.toggle("is-active", visible);
    if (!visible) {
      this.scrubbing = false;
    }
  }

  setVideo(video: VideoCard, favorite: boolean) {
    this.titleEl.textContent = video.title;
    this.titleEl.title = video.title;
    this.upEl.textContent = video.author ? `UP · ${video.author}` : "B 站视频";
    this.setFavorite(favorite);
    this.error = "";
    this.errorEl.hidden = true;
    this.curEl.textContent = "00:00";
    this.durEl.textContent = formatDuration(video.duration);
    this.seekEl.value = "0";
    this.seekEl.style.setProperty("--p", "0%");
    this.duration = video.duration || 0;
    this.playing = false;
    this.ended = false;
    this.setLoading(true, "正在解析 3D 视频流…");
  }

  setQuality(label: string) {
    this.qualityEl.textContent = label || "高清 720P";
  }

  setFavorite(favorite: boolean) {
    this.favorite = favorite;
    this.favBtn.classList.toggle("active", favorite);
    this.favBtn.innerHTML = icon(favorite ? "heartFill" : "heart", 18);
    this.favBtn.title = favorite ? "取消收藏" : "收藏到本地";
  }

  setLoading(loading: boolean, title?: string, sub?: string) {
    this.loading = loading;
    if (loading) {
      this.error = "";
      this.errorEl.hidden = true;
      if (title) this.loadingTitle.textContent = title;
      if (sub) this.loadingSub.textContent = sub;
    }
    this.loadingEl.hidden = !loading;
    this.syncPlayButtons();
  }

  setError(message: string | null) {
    this.error = message || "";
    this.loading = false;
    this.loadingEl.hidden = true;
    this.errorEl.hidden = !this.error;
    if (this.error) this.errorMsgEl.textContent = truncate(this.error, 120);
    this.syncPlayButtons();
  }

  setBuffering(buffering: boolean) {
    this.bufferingEl.hidden = !buffering || !!this.error || this.loading;
  }

  setState(state: PlaybackState, buffering: boolean, loading: boolean) {
    this.playing = state.playing;
    this.ended = !!state.ended;
    this.duration = state.duration || this.duration;
    if (!this.scrubbing) {
      const f = this.duration > 0 ? state.time / this.duration : 0;
      this.seekEl.value = String(Math.round(Math.max(0, Math.min(1, f)) * 1000));
      this.seekEl.style.setProperty("--p", `${(Math.max(0, Math.min(1, f)) * 100).toFixed(2)}%`);
      this.curEl.textContent = formatDuration(state.time);
    }
    if (this.duration > 0) this.durEl.textContent = formatDuration(this.duration);
    this.setBuffering(buffering && state.playing);
    if (loading && !this.error) {
      this.loadingEl.hidden = false;
      this.errorEl.hidden = true;
    } else if (!this.error) {
      this.loadingEl.hidden = true;
    }
    this.syncPlayButtons();
  }

  private syncPlayButtons() {
    const playable = !this.loading && !this.error;
    const showCenter = playable && !this.playing;
    this.centerPlay.hidden = !showCenter;
    this.centerPlay.innerHTML = icon(this.ended ? "replay" : "play", 38);
    this.centerPlay.classList.toggle("is-replay", this.ended);
    this.dockPlay.innerHTML = icon(this.playing ? "pause" : this.ended ? "replay" : "play", 20);
    this.dockPlay.disabled = !playable;
  }

  setVolumeState(volume: number, muted: boolean) {
    this.volume = volume;
    this.muted = muted;
    const pct = Math.round(Math.max(0, Math.min(1, muted ? 0 : volume)) * 100);
    this.volumeEl.value = String(pct);
    this.volumeEl.style.setProperty("--p", `${pct}%`);
    this.muteBtn.innerHTML = icon(muted || volume <= 0.005 ? "mute" : "volume", 18);
    this.muteBtn.classList.toggle("active", muted);
  }

  setCurve(on: boolean) {
    this.curveOn = on;
    this.curveBtn.classList.toggle("on", on);
    this.curveBtn.innerHTML = `${icon("film", 14)} <span>${on ? "曲面屏" : "平面屏"}</span>`;
  }

  setDanmaku(on: boolean) {
    this.danmakuOn = on;
    this.danmakuBtn.classList.toggle("on", on);
    this.danmakuBtn.innerHTML = `${icon("sparkles", 14)} <span>弹幕 ${on ? "开" : "关"}</span>`;
  }

  setImmersive(on: boolean) {
    this.immersive = on;
    this.immersiveBtn.innerHTML = `${icon(on ? "shrink" : "expand", 15)} <span>${on ? "退出沉浸" : "沉浸"}</span>`;
  }
}