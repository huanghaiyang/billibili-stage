import { icon } from "../icons";
import {
  categoryBlurb,
  categoryLabel,
  DANMAKU_AREA_OPTIONS,
  DANMAKU_DENSITY_OPTIONS,
  DANMAKU_OPACITY_OPTIONS,
  DANMAKU_SCALE_OPTIONS,
  DANMAKU_SPEED_OPTIONS,
  escapeHtml,
  formatBytes,
  formatCount,
  formatDuration,
  formatSpeed,
  normalizeDanmakuSettings,
  truncate,
  type DanmakuSettings,
  type DownloadJob,
  type PlaybackState,
  type VideoCard,
} from "../types";

export interface QualityMenuItem {
  value: string;
  label: string;
  /** 徽标：HDR / 杜比视界 / 4K / 60帧 / 高码率 / 8K / 杜比音效 */
  tags?: string[];
  /** 当前账号下不可用原因（需登录 / 需大会员）；为空表示可播放 */
  note?: string;
  disabled?: boolean;
  /** 是否为本次播放实际命中的档位（上游可能降档，如匿名播放 PGC 只有 360P） */
  current?: boolean;
}

/** 下载面板中的清晰度选项。 */
export interface DownloadQualityItem {
  value: string;
  label: string;
  tags?: string[];
  note?: string;
  disabled?: boolean;
}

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
  onToggleGlow: () => void;
  onSelectQuality: (value: string) => void;
  onDanmakuSettings: (patch: Partial<DanmakuSettings>) => void;
  /** 下载面板：开始下载（quality 为 auto / 720 / qn125 等） */
  onStartDownload: (quality: string) => void;
  /** 下载面板操作：start / cancel / retry / reveal / remove / remove-file / open-dir */
  onDownloadAction: (action: string, id?: string) => void;
  onToggleFavorite: () => void;
  onImmersive: () => void;
  onToggleFullscreen: () => void;
  onRetry: () => void;
  onOpenBili: () => void;
}

export class CinemaOverlay {
  readonly root: HTMLElement;
  private titleEl!: HTMLElement;
  private upEl!: HTMLElement;
  private qualityEl!: HTMLButtonElement;
  private qualityMenuEl!: HTMLElement;
  private dmPanelEl!: HTMLElement;
  private dmBodyEl!: HTMLElement;
  private dmSettingsBtn!: HTMLButtonElement;
  private dlPanelEl!: HTMLElement;
  private dlBodyEl!: HTMLElement;
  private dlBtn!: HTMLButtonElement;
  private fullscreenBtn!: HTMLButtonElement;
  private dlPanelOpen = false;
  private dlQualities: DownloadQualityItem[] = [];
  private dlQualityValue = "auto";
  private dlJobs: DownloadJob[] = [];
  private dlBvid = "";
  private dlDir = "";
  private dlFfmpeg = true;
  private dlBusy = false;
  private dmPanelOpen = false;
  private qualityMenuOpen = false;
  private qualityLabel = "高清 720P";
  private qualityBadges: string[] = [];
  private qualityItems: QualityMenuItem[] = [];
  private qualityValue = "auto";
  private dmSettings: DanmakuSettings = normalizeDanmakuSettings({});
  private favBtn!: HTMLButtonElement;
  private immersiveBtn!: HTMLButtonElement;
  private loadingEl!: HTMLElement;
  private loadingTitle!: HTMLElement;
  private loadingSub!: HTMLElement;
  private loadingBar!: HTMLElement;
  private loadingFill!: HTMLElement;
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
  private glowBtn!: HTMLButtonElement;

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
            <span class="quality-wrap">
              <button id="cin-quality" class="quality-tag clickable" data-act="quality-menu" title="调整视频清晰度" aria-haspopup="listbox" aria-expanded="false"><span class="q-text">高清 720P</span><span class="caret">${icon("chevronRight", 11)}</span></button>
              <div class="pop-menu" id="cin-quality-menu" role="listbox" aria-label="视频清晰度" hidden></div>
            </span><span class="sep">·</span>
            <span>3D 曲面放映厅</span>
          </div>
        </div>
        <div class="cin-top-right">
          <button class="icon-btn glass" data-act="download" id="cin-download" title="下载到本地" aria-label="下载到本地" aria-expanded="false">${icon("download", 18)}</button>
          <button class="icon-btn glass" data-act="fullscreen" id="cin-fullscreen" title="真全屏（F）" aria-label="全屏">${icon("expand", 18)}</button>
          <button class="icon-btn glass" data-act="favorite" id="cin-fav" title="收藏 / 取消收藏" aria-label="收藏">${icon("heart", 18)}</button>
          <button class="btn btn-glass btn-sm" data-act="immersive" id="cin-immersive">${icon("expand", 15)} <span>沉浸</span></button>
        </div>
      </div>

      <div class="cin-loading center-card glass-strong" id="cin-loading">
        <div class="spinner"></div>
        <div class="center-body">
          <div class="center-text"><b id="cin-loading-title">正在解析 3D 视频流…</b><span id="cin-loading-sub">获取匿名 720P 播放地址 · 预热曲面巨幕</span></div>
          <div class="cin-loading-bar" id="cin-loading-bar" hidden><i id="cin-loading-fill"></i></div>
        </div>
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
          <button class="pill-toggle on" id="cin-glow" data-act="glow" title="开关舞台炫光（Bloom 辉光 / 银幕光晕）">${icon("sun", 14)} <span>炫光 开</span></button>
          <button class="pill-toggle on" id="cin-curve" data-act="curve" title="切换曲面 / 平面银幕（C）">${icon("film", 14)} <span>曲面屏</span></button>
          <button class="pill-toggle on" id="cin-danmaku" data-act="danmaku" title="开关弹幕层（D）">${icon("sparkles", 14)} <span>弹幕 开</span></button>
          <button class="pill-toggle icon-only" id="cin-dm-settings" data-act="danmaku-settings" title="弹幕设置（不透明度 / 字号 / 速度 / 密度 / 区域）" aria-label="弹幕设置" aria-expanded="false">${icon("settings", 14)}</button>
        </div>
      </div>

      <div class="dm-panel glass-strong" id="cin-dm-panel" hidden>
        <div class="dm-panel-head">
          <b>弹幕设置</b>
          <button class="icon-btn sm" data-act="dm-close" title="关闭" aria-label="关闭弹幕设置">${icon("close", 14)}</button>
        </div>
        <div class="dm-panel-body" id="cin-dm-body"></div>
      </div>

      <div class="dl-panel glass-strong" id="cin-dl-panel" hidden>
        <div class="dm-panel-head">
          <b>下载到本地</b>
          <button class="icon-btn sm" data-act="dl-close" title="关闭" aria-label="关闭下载面板">${icon("close", 14)}</button>
        </div>
        <div class="dl-panel-body" id="cin-dl-body"></div>
      </div>
    `;
    container.appendChild(this.root);

    this.titleEl = this.q("#cin-title");
    this.upEl = this.q("#cin-up");
    this.qualityEl = this.q<HTMLButtonElement>("#cin-quality");
    this.qualityMenuEl = this.q("#cin-quality-menu");
    this.dmPanelEl = this.q("#cin-dm-panel");
    this.dmBodyEl = this.q("#cin-dm-body");
    this.dmSettingsBtn = this.q<HTMLButtonElement>("#cin-dm-settings");
    this.dlPanelEl = this.q("#cin-dl-panel");
    this.dlBodyEl = this.q("#cin-dl-body");
    this.dlBtn = this.q<HTMLButtonElement>("#cin-download");
    this.fullscreenBtn = this.q<HTMLButtonElement>("#cin-fullscreen");
    this.favBtn = this.q<HTMLButtonElement>("#cin-fav");
    this.immersiveBtn = this.q<HTMLButtonElement>("#cin-immersive");
    this.loadingEl = this.q("#cin-loading");
    this.loadingTitle = this.q("#cin-loading-title");
    this.loadingSub = this.q("#cin-loading-sub");
    this.loadingBar = this.q("#cin-loading-bar");
    this.loadingFill = this.q("#cin-loading-fill");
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
    this.glowBtn = this.q<HTMLButtonElement>("#cin-glow");

    this.root.addEventListener("click", (ev) => {
      const target = ev.target as HTMLElement;

      // 下载面板：选择清晰度 / 开始下载 / 任务操作
      if (target.closest("#cin-dl-panel")) {
        const qBtn = target.closest<HTMLElement>("[data-dl-q]");
        if (qBtn) {
          if (qBtn.hasAttribute("disabled")) return;
          this.dlQualityValue = qBtn.dataset.dlQ || "auto";
          this.renderDownloadBody();
          return;
        }
        const actBtn = target.closest<HTMLElement>("[data-dl-action]");
        if (actBtn) {
          const act = actBtn.dataset.dlAction || "";
          const id = actBtn.dataset.dlId || undefined;
          if (act === "start") {
            if (this.dlBusy) return;
            this.cb.onStartDownload(this.dlQualityValue);
          } else if (act === "select") {
            this.dlQualityValue = actBtn.dataset.dlQ || "auto";
            this.renderDownloadBody();
          } else if (act) {
            this.cb.onDownloadAction(act, id);
          }
        }
        return;
      }

      // 弹幕设置面板内的选项
      const dmOpt = target.closest<HTMLElement>(
        "[data-dm-opacity],[data-dm-scale],[data-dm-speed],[data-dm-density],[data-dm-area],[data-dm-toggle]",
      );
      if (dmOpt) {
        if (dmOpt.hasAttribute("data-dm-toggle")) {
          this.cb.onToggleDanmaku();
        } else if (dmOpt.dataset.dmOpacity !== undefined) {
          this.cb.onDanmakuSettings({ opacity: Number(dmOpt.dataset.dmOpacity) });
        } else if (dmOpt.dataset.dmScale !== undefined) {
          this.cb.onDanmakuSettings({ scale: Number(dmOpt.dataset.dmScale) });
        } else if (dmOpt.dataset.dmSpeed !== undefined) {
          this.cb.onDanmakuSettings({ speed: Number(dmOpt.dataset.dmSpeed) });
        } else if (dmOpt.dataset.dmDensity !== undefined) {
          this.cb.onDanmakuSettings({ density: dmOpt.dataset.dmDensity as DanmakuSettings["density"] });
        } else if (dmOpt.dataset.dmArea !== undefined) {
          this.cb.onDanmakuSettings({ area: dmOpt.dataset.dmArea as DanmakuSettings["area"] });
        }
        return;
      }
      // 清晰度菜单选项
      const qOpt = target.closest<HTMLElement>("[data-q]");
      if (qOpt) {
        if (qOpt.hasAttribute("disabled")) return;
        const value = qOpt.dataset.q || "auto";
        this.closePopups();
        this.cb.onSelectQuality(value);
        return;
      }
      // 点击弹层空白处不关闭
      if (target.closest("#cin-dm-panel") || target.closest("#cin-quality-menu")) return;

      const btn = target.closest<HTMLElement>("[data-act]");
      if (!btn) {
        this.closePopups();
        return;
      }
      const act = btn.dataset.act;
      if (act === "quality-menu") {
        this.setQualityMenuOpen(!this.qualityMenuOpen);
        return;
      }
      if (act === "danmaku-settings") {
        this.setDmPanelOpen(!this.dmPanelOpen);
        return;
      }
      if (act === "download") {
        this.setDlPanelOpen(!this.dlPanelOpen);
        return;
      }
      if (act === "dl-close") {
        this.setDlPanelOpen(false);
        return;
      }
      this.closePopups();
      switch (act) {
        case "back":
          this.cb.onBack();
          break;
        case "fullscreen":
          this.cb.onToggleFullscreen();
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
        case "glow":
          this.cb.onToggleGlow();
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
      this.closePopups();
    }
  }

  setVideo(video: VideoCard, favorite: boolean) {
    this.closePopups();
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

  setQuality(label: string, badges: string[] = []) {
    this.qualityLabel = label || "高清 720P";
    this.qualityBadges = badges;
    const badgeHtml = badges
      .slice(0, 2)
      .map((b) => `<span class="q-badge hdr">${escapeHtml(b)}</span>`)
      .join("");
    this.qualityEl.innerHTML = `<span class="q-text">${escapeHtml(this.qualityLabel)}</span>${badgeHtml}<span class="caret">${icon("chevronRight", 11)}</span>`;
    this.qualityEl.title = badges.length ? `当前清晰度：${this.qualityLabel}（支持 ${badges.join(" / ")}）` : "调整视频清晰度";
  }

  /** 更新清晰度下拉菜单：options 由完整的视频清晰度目录生成，activeValue 为用户当前偏好。 */
  setQualityOptions(options: QualityMenuItem[], activeValue: string) {
    this.qualityItems = options;
    this.qualityValue = activeValue || "auto";
    this.renderQualityMenu();
  }

  private renderQualityMenu() {
    if (this.qualityItems.length === 0) {
      this.qualityMenuEl.innerHTML = `<div class="pop-empty">正在获取可用清晰度…</div>`;
      return;
    }
    this.qualityMenuEl.innerHTML = this.qualityItems
      .map((opt) => {
        const active = !opt.disabled && opt.value === this.qualityValue;
        const tags = (opt.tags || [])
          .map((t) => `<span class="q-badge ${t === "HDR" || t === "杜比视界" ? "hdr" : t === "4K" || t === "8K" ? "uhd" : ""}">${escapeHtml(t)}</span>`)
          .join("");
        const cur = opt.current ? `<span class="pop-item-tag">当前实际</span>` : "";
        const note = opt.note ? `<span class="pop-item-sub">${escapeHtml(opt.note)}</span>` : "";
        return `<button class="pop-item${active ? " active" : ""}${opt.disabled ? " disabled" : ""}" data-q="${escapeHtml(opt.value)}" role="option" aria-selected="${active}" ${opt.disabled ? `disabled aria-disabled="true"` : ""}>
          <span class="pop-item-main">
            <span class="pop-item-label">${escapeHtml(opt.label)}${tags}${cur}</span>
            ${note}
          </span>
          <span class="pop-item-check">${active ? icon("check", 14) : opt.disabled ? icon("mute", 13) : ""}</span>
        </button>`;
      })
      .join("");
  }

  private setQualityMenuOpen(open: boolean) {
    this.qualityMenuOpen = open;
    this.qualityMenuEl.hidden = !open;
    this.qualityEl.classList.toggle("open", open);
    this.qualityEl.setAttribute("aria-expanded", open ? "true" : "false");
    if (open) {
      this.setDmPanelOpen(false);
      this.setDlPanelOpen(false);
    }
  }

  private setDmPanelOpen(open: boolean) {
    this.dmPanelOpen = open;
    this.dmPanelEl.hidden = !open;
    this.dmSettingsBtn.classList.toggle("on", open);
    this.dmSettingsBtn.setAttribute("aria-expanded", open ? "true" : "false");
    if (open) {
      this.renderDmBody();
      this.setQualityMenuOpen(false);
      this.setDlPanelOpen(false);
    }
  }

  private setDlPanelOpen(open: boolean) {
    this.dlPanelOpen = open;
    this.dlPanelEl.hidden = !open;
    this.dlBtn.classList.toggle("active", open);
    this.dlBtn.setAttribute("aria-expanded", open ? "true" : "false");
    if (open) {
      this.renderDownloadBody();
      this.setQualityMenuOpen(false);
      this.setDmPanelOpen(false);
    }
  }

  /** 下载面板数据：清晰度选项 + 当前视频的下载任务 + 保存目录 / ffmpeg 状态。 */
  setDownloadData(data: {
    bvid?: string;
    qualities?: DownloadQualityItem[];
    jobs?: DownloadJob[];
    dir?: string;
    ffmpeg?: boolean;
    busy?: boolean;
  }) {
    if (data.bvid !== undefined) this.dlBvid = data.bvid;
    if (data.qualities !== undefined) {
      const prev = this.dlQualities;
      this.dlQualities = data.qualities;
      // 之前选中的档位若已不存在或不可用，回到自动
      const stillOk = this.dlQualityValue === "auto" || data.qualities.some((q) => q.value === this.dlQualityValue && !q.disabled);
      if (!stillOk || prev.length === 0) this.dlQualityValue = "auto";
    }
    if (data.jobs !== undefined) this.dlJobs = data.jobs;
    if (data.dir !== undefined) this.dlDir = data.dir;
    if (data.ffmpeg !== undefined) this.dlFfmpeg = data.ffmpeg;
    if (data.busy !== undefined) this.dlBusy = data.busy;
    this.renderDownloadBody();
  }

  private renderDownloadBody() {
    const qs = this.dlQualities;
    const jobs = this.dlJobs.filter((j) => !this.dlBvid || j.bvid === this.dlBvid);
    const qHtml =
      qs.length === 0
        ? `<div class="dl-empty">正在读取该视频的完整清晰度列表…</div>`
        : qs
            .map((q) => {
              const active = q.value === this.dlQualityValue && !q.disabled;
              const tags = (q.tags || [])
                .map((t) => `<span class="q-badge ${t === "HDR" || t === "杜比视界" ? "hdr" : t === "4K" || t === "8K" ? "uhd" : ""}">${escapeHtml(t)}</span>`)
                .join("");
              const note = q.note ? `<span class="dl-q-note">${escapeHtml(q.note)}</span>` : "";
              return `<button class="dl-q-item${active ? " active" : ""}${q.disabled ? " disabled" : ""}" data-dl-q="${escapeHtml(q.value)}" ${q.disabled ? "disabled" : ""}>
                <span class="dl-q-main"><span class="dl-q-label">${escapeHtml(q.label)}</span>${tags}${note}</span>
                <span class="dl-q-radio">${active ? icon("check", 12) : ""}</span>
              </button>`;
            })
            .join("");
    const playable = qs.filter((q) => !q.disabled).length;
    const jobsHtml =
      jobs.length === 0
        ? ""
        : `<div class="dl-jobs"><div class="dl-jobs-title">本视频下载任务</div>${jobs.map((j) => this.renderDlJob(j)).join("")}</div>`;
    this.dlBodyEl.innerHTML = `
      <div class="dl-section-title"><span>清晰度</span><em>${qs.length ? `${playable}/${qs.length} 档当前可用` : ""}</em></div>
      <div class="dl-q-list">${qHtml}</div>
      ${this.dlFfmpeg ? "" : `<div class="dl-warn">${icon("info", 13)} 未检测到 ffmpeg：DASH 档位会自动改用单文件直下（实际清晰度以成片为准）。</div>`}
      <div class="dl-start-row">
        <button class="btn btn-primary btn-sm dl-start" data-dl-action="start" ${qs.length === 0 || this.dlBusy ? "disabled" : ""}>${icon("download", 14)} ${this.dlBusy ? "正在创建任务…" : "开始下载"}</button>
        <button class="dl-link" data-dl-action="open-dir" title="${escapeHtml(this.dlDir)}">${icon("folder", 13)} 打开下载文件夹</button>
      </div>
      ${jobsHtml}
      <div class="dl-foot" title="${escapeHtml(this.dlDir)}">保存目录：${escapeHtml(truncate(this.dlDir || "data/downloads", 46))}</div>
    `;
  }

  private renderDlJob(j: DownloadJob): string {
    const active = ["queued", "resolving", "downloading", "merging"].includes(j.status);
    const pct = Math.max(0, Math.min(100, Math.round((j.progress || 0) * 100)));
    const statusLabel = j.status === "done" ? "已完成" : j.status === "error" ? "下载失败" : j.status === "canceled" ? "已取消" : j.phase || "下载中";
    const badges = [
      j.hdr ? `<span class="q-badge hdr">HDR</span>` : "",
      j.dolby_vision ? `<span class="q-badge hdr">杜比视界</span>` : "",
      j.needs_merge ? `<span class="q-badge">DASH 合流</span>` : "",
    ].join("");
    const bytes = j.total > 0 ? `${formatBytes(j.downloaded)} / ${formatBytes(j.total)}` : j.downloaded > 0 ? formatBytes(j.downloaded) : "";
    const speed = active && j.speed > 0 ? ` · ${formatSpeed(j.speed)}` : "";
    let actions = "";
    if (active) {
      actions += `<button class="dl-act" data-dl-action="cancel" data-dl-id="${escapeHtml(j.id)}">取消</button>`;
    } else if (j.status === "error" || j.status === "canceled") {
      actions += `<button class="dl-act" data-dl-action="retry" data-dl-id="${escapeHtml(j.id)}">重试</button>`;
    } else if (j.status === "done") {
      actions += `<button class="dl-act" data-dl-action="reveal" data-dl-id="${escapeHtml(j.id)}">打开位置</button>`;
    }
    if (!active) {
      actions += `<button class="dl-act" data-dl-action="remove" data-dl-id="${escapeHtml(j.id)}">移除</button>`;
      if (j.status === "done") {
        actions += `<button class="dl-act danger" data-dl-action="remove-file" data-dl-id="${escapeHtml(j.id)}">删除文件</button>`;
      }
    }
    return `<div class="dl-job ${escapeHtml(j.status)}">
      <div class="dl-job-top">
        <span class="dl-job-name" title="${escapeHtml(j.file_name || j.title)}">${escapeHtml(j.quality_label || `qn${j.qn}`)} ${badges}</span>
        <span class="dl-job-pct">${j.status === "done" ? "100%" : active ? `${pct}%` : ""}</span>
      </div>
      <div class="dl-bar"><i style="width:${j.status === "done" ? 100 : pct}%"></i></div>
      <div class="dl-job-meta">${escapeHtml(statusLabel)}${bytes ? ` · ${bytes}` : ""}${speed}${j.status === "done" ? ` · ${escapeHtml(truncate(j.file_name, 28))}` : ""}</div>
      ${j.error ? `<div class="dl-job-err">${escapeHtml(truncate(j.error, 80))}</div>` : ""}
      <div class="dl-job-actions">${actions}</div>
    </div>`;
  }

  private closePopups(): boolean {
    const had = this.qualityMenuOpen || this.dmPanelOpen || this.dlPanelOpen;
    if (this.qualityMenuOpen) this.setQualityMenuOpen(false);
    if (this.dmPanelOpen) this.setDmPanelOpen(false);
    if (this.dlPanelOpen) this.setDlPanelOpen(false);
    return had;
  }

  /** 外部（切换视频、Esc）关闭弹出层；返回关闭前是否有弹层处于打开状态。 */
  closeMenus(): boolean {
    return this.closePopups();
  }

  /** 同步弹幕设置到面板（即时生效、打开状态时实时重绘选中项）。 */
  setDanmakuSettings(next: Partial<DanmakuSettings>) {
    this.dmSettings = normalizeDanmakuSettings({ ...this.dmSettings, ...next });
    if (this.dmPanelOpen) this.renderDmBody();
  }

  private renderDmBody() {
    const s = this.dmSettings;
    const pct = (v: number) => `${Math.round(v * 100)}%`;
    const seg = (attr: string, value: string, label: string, active: boolean) =>
      `<button class="seg-btn${active ? " active" : ""}" data-${attr}="${escapeHtml(value)}">${escapeHtml(label)}</button>`;
    const scaleLabel = (v: number) => (v <= 0.85 ? "小" : v <= 1.05 ? "中" : v <= 1.3 ? "大" : "特大");
    const speedLabel = (v: number) => (v < 0.85 ? "慢" : v < 1.2 ? "标准" : "快");
    this.dmBodyEl.innerHTML = `
      <div class="dm-row">
        <span class="dm-label">弹幕开关</span>
        <div class="dm-control"><button class="dm-switch${this.danmakuOn ? " on" : ""}" data-dm-toggle>${this.danmakuOn ? "已开启" : "已关闭"}</button></div>
      </div>
      <div class="dm-row">
        <span class="dm-label">不透明度<em>${pct(s.opacity)}</em></span>
        <div class="dm-control seg">${DANMAKU_OPACITY_OPTIONS.map((v) =>
          seg("dm-opacity", String(v), pct(v), Math.abs(s.opacity - v) < 0.03),
        ).join("")}</div>
      </div>
      <div class="dm-row">
        <span class="dm-label">字号<em>${scaleLabel(s.scale)}</em></span>
        <div class="dm-control seg">${DANMAKU_SCALE_OPTIONS.map((v) =>
          seg("dm-scale", String(v), scaleLabel(v), Math.abs(s.scale - v) < 0.03),
        ).join("")}</div>
      </div>
      <div class="dm-row">
        <span class="dm-label">速度<em>${speedLabel(s.speed)}</em></span>
        <div class="dm-control seg">${DANMAKU_SPEED_OPTIONS.map((v) =>
          seg("dm-speed", String(v), speedLabel(v), Math.abs(s.speed - v) < 0.03),
        ).join("")}</div>
      </div>
      <div class="dm-row">
        <span class="dm-label">密度<em>${DANMAKU_DENSITY_OPTIONS.find((o) => o.value === s.density)?.label ?? "标准"}</em></span>
        <div class="dm-control seg">${DANMAKU_DENSITY_OPTIONS.map((o) =>
          seg("dm-density", o.value, o.label, s.density === o.value),
        ).join("")}</div>
      </div>
      <div class="dm-row">
        <span class="dm-label">显示区域<em>${DANMAKU_AREA_OPTIONS.find((o) => o.value === s.area)?.label ?? "全屏"}</em></span>
        <div class="dm-control seg">${DANMAKU_AREA_OPTIONS.map((o) =>
          seg("dm-area", o.value, o.label, s.area === o.value),
        ).join("")}</div>
      </div>
    `;
  }

  setFavorite(favorite: boolean) {
    this.favorite = favorite;
    this.favBtn.classList.toggle("active", favorite);
    this.favBtn.innerHTML = icon(favorite ? "heartFill" : "heart", 18);
    this.favBtn.title = favorite ? "取消收藏" : "收藏到本地";
  }

  /**
   * 加载遮罩。`progress` 为 0–1 时在文字下方显示进度条（合流播放下载/合流进度）；
   * 传 `null` 或省略时隐藏进度条。
   */
  setLoading(loading: boolean, title?: string, sub?: string, progress?: number | null) {
    this.loading = loading;
    if (loading) {
      this.error = "";
      this.errorEl.hidden = true;
      if (title) this.loadingTitle.textContent = title;
      if (sub) this.loadingSub.textContent = sub;
      const showBar = typeof progress === "number" && Number.isFinite(progress);
      this.loadingBar.hidden = !showBar;
      if (showBar) {
        const pct = Math.max(0, Math.min(100, Math.round(progress * 1000) / 10));
        this.loadingFill.style.width = `${pct}%`;
      }
    } else {
      this.loadingBar.hidden = true;
    }
    this.loadingEl.hidden = !loading;
    this.syncPlayButtons();
  }

  setError(message: string | null) {
    this.error = message || "";
    this.loading = false;
    this.loadingEl.hidden = true;
    this.loadingBar.hidden = true;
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
    if (this.dmPanelOpen) this.renderDmBody();
  }

  /** 舞台炫光开关：同步底部控制条按钮的高亮图标与文案。 */
  setGlow(on: boolean) {
    this.glowBtn.classList.toggle("on", on);
    this.glowBtn.innerHTML = `${icon("sun", 14)} <span>炫光 ${on ? "开" : "关"}</span>`;
    this.glowBtn.title = on ? "舞台炫光已开启（点击关闭 Bloom 辉光与银幕光晕）" : "舞台炫光已关闭（点击重新开启）";
    this.glowBtn.setAttribute("aria-pressed", on ? "true" : "false");
  }

  setImmersive(on: boolean) {
    this.immersive = on;
    this.immersiveBtn.innerHTML = `${icon(on ? "shrink" : "expand", 15)} <span>${on ? "退出沉浸" : "沉浸"}</span>`;
  }

  /** 真全屏状态：切换按钮图标/标题，并同步页面语义（隐藏其余壳 UI 由 CSS 处理）。 */
  setFullscreen(on: boolean) {
    this.fullscreenBtn.innerHTML = icon(on ? "shrink" : "expand", 18);
    this.fullscreenBtn.classList.toggle("active", on);
    this.fullscreenBtn.title = on ? "退出全屏（Esc / F）" : "真全屏（F）";
    this.fullscreenBtn.setAttribute("aria-label", on ? "退出全屏" : "全屏");
  }
}