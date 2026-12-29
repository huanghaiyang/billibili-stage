import { imgUrl } from "../api";
import { icon } from "../icons";
import {
  categoryGroupOf,
  categoryGroups,
  categoryIconKey,
  DANMAKU_AREA_OPTIONS,
  DANMAKU_DENSITY_OPTIONS,
  DANMAKU_OPACITY_OPTIONS,
  DANMAKU_SCALE_OPTIONS,
  DANMAKU_SPEED_OPTIONS,
  escapeHtml,
  formatBytes,
  formatCount,
  formatDate,
  formatDuration,
  formatSpeed,
  formatTime,
  truncate,
  type AccountInfo,
  type DownloadJob,
  type HistoryItem,
  type PublicSettings,
  type SearchResponse,
  type SettingsPatch,
  type StateSnapshot,
  type VideoCard,
} from "../types";

export type ShellPage = "explore" | "watch" | "search" | "favorites" | "history" | "downloads" | "settings";

export interface DownloadsPayload {
  items: DownloadJob[];
  dir: string;
  ffmpeg: boolean;
  active: number;
  defaultDir: string;
  bvid: string;
}

export interface PlayerBarState {
  video: VideoCard | null;
  playing: boolean;
  time: number;
  duration: number;
  quality: string;
  favorite: boolean;
  ended: boolean;
  error?: string;
}

export interface ChromeState {
  page: ShellPage;
  category: string;
  title: string;
  subtitle: string;
  favoritesCount: number;
  historyCount: number;
  downloadsCount?: number;
  immersive: boolean;
  player: PlayerBarState;
}

export interface ShellCallbacks {
  onNav: (page: ShellPage) => void;
  onCategory: (id: string) => void;
  onSearchSubmit: (keyword: string) => void;
  onSearchPage: (page: number) => void;
  onRetrySearch: () => void;
  onQuickSearch: (keyword: string) => void;
  onRefresh: () => void;
  onImmersive: () => void;
  onPlayToggle: () => void;
  onPrev: () => void;
  onNext: () => void;
  onSeekFraction: (fraction: number) => void;
  onFavoriteToggle: () => void;
  onOpenBili: () => void;
  onPlayCard: (card: VideoCard, origin: "search" | "favorites" | "history", resume?: number) => void;
  onRemoveFavorite: (card: VideoCard) => void;
  onClearFavorites: () => void;
  onRemoveHistory: (bvid: string) => void;
  onClearHistory: () => void;
  onSaveSessdata: (value: string) => void;
  onClearSessdata: () => void;
  onSettingsPatch: (patch: SettingsPatch) => void;
  onDownloadAction: (action: string, id?: string) => void;
  onRefreshDownloads: () => void;
  onClosePanel: () => void;
  onGoExplore: () => void;
}

const QUICK_SEARCHES = ["Rust 编程", "原神", "美食探店", "科幻短片", "音乐现场", "数码评测"];

interface SearchPanelData {
  keyword: string;
  loading: boolean;
  error: string;
  page: number;
  resp: SearchResponse | null;
}

/** 浏览器独立版的原生风格壳（侧栏、顶栏、播放条）与搜索/收藏/历史/设置面板。 */
export class StandaloneShell {
  private sideCatsEl!: HTMLElement;
  private navBtns: HTMLElement[] = [];
  private expandedGroups = new Set<string>();
  private activePage: ShellPage = "explore";
  private activeCategory = "popular";
  private titleEl!: HTMLElement;
  private subtitleEl!: HTMLElement;
  private searchInput!: HTMLInputElement;
  private refreshBtn!: HTMLButtonElement;
  private immersiveBtn!: HTMLButtonElement;
  private watchBadge!: HTMLElement;
  private favCountEl!: HTMLElement;
  private hisCountEl!: HTMLElement;
  private dlCountEl!: HTMLElement;

  private spEmpty!: HTMLElement;
  private spMain!: HTMLElement;
  private spCoverImg!: HTMLImageElement;
  private spTitle!: HTMLElement;
  private spSub!: HTMLElement;
  private spPlay!: HTMLButtonElement;
  private spFav!: HTMLButtonElement;
  private spCur!: HTMLElement;
  private spDur!: HTMLElement;
  private spFill!: HTMLElement;
  private spTrack!: HTMLElement;
  private lastCoverBvid = "";

  private panelOpen = false;
  private panelPage: ShellPage = "search";
  private confirmClear: "favorites" | "history" | "download-file" | null = null;
  private confirmId = "";
  private confirmTimer: number | null = null;
  private panelCards = new Map<string, VideoCard>();
  private panelResume = new Map<string, number>();
  private panelOrigin: "search" | "favorites" | "history" = "search";
  private lastSearch: SearchPanelData | null = null;
  private lastFavs: VideoCard[] | null = null;
  private lastHistory: HistoryItem[] | null = null;
  private lastSettings: { settings: PublicSettings; account: AccountInfo; dataDir: string; version: string } | null = null;
  private lastDownloads: DownloadsPayload | null = null;
  private sessDraft = "";
  private dlDirDraft = "";

  constructor(
    private readonly root: HTMLElement,
    private readonly panelRoot: HTMLElement,
    private readonly cb: ShellCallbacks,
  ) {
    this.build();
  }

  // ------------------------------------------------------------------
  // 壳
  // ------------------------------------------------------------------

  private build() {
    this.root.innerHTML = `
      <aside class="sh-side">
        <div class="sh-brand">
          <img src="./icon.png" alt="" class="sh-logo" />
          <div class="sh-brand-text"><b>BiliStage</b><span>哔哩星幕 · 3D 客户端</span></div>
        </div>
        <div class="sh-side-line"></div>
        <div class="sh-side-scroll">
          <div class="sh-label">探索</div>
          <button class="sh-nav" data-nav="explore">${icon("compass", 17)}<span>发现 3D</span><em class="badge pink">星轨</em></button>
          <button class="sh-nav" data-nav="watch">${icon("tv", 17)}<span>3D 放映厅</span><em class="badge" id="sh-watch-badge" hidden></em></button>
          <div class="sh-label">内容分区 · 全部分区</div>
          <div id="sh-cats"></div>
          <div class="sh-label">我的内容库</div>
          <button class="sh-nav" data-nav="favorites">${icon("heart", 17)}<span>我的收藏</span><em class="badge" id="sh-fav-count">0</em></button>
          <button class="sh-nav" data-nav="history">${icon("clock", 17)}<span>观看历史</span><em class="badge" id="sh-his-count">0</em></button>
          <button class="sh-nav" data-nav="downloads">${icon("download", 17)}<span>下载管理</span><em class="badge" id="sh-dl-count" hidden>0</em></button>
          <button class="sh-nav" data-nav="settings">${icon("settings", 17)}<span>设置</span></button>
        </div>
        <div class="sh-side-line"></div>
        <div class="sh-side-foot">
          <div class="sh-status">
            <span class="live-dot"></span>
            <div><b>Web 独立版在线</b><span>本地 Rust 服务 · Three.js 舞台</span></div>
          </div>
        </div>
      </aside>
      <header class="sh-top">
        <div class="sh-top-titles">
          <b id="sh-title">发现 3D</b>
          <span id="sh-subtitle">星轨画廊</span>
        </div>
        <div class="sh-top-actions">
          <div class="sh-search">${icon("search", 16)}<input id="sh-search-input" type="search" placeholder="搜索视频、UP 主、关键词…" autocomplete="off" /></div>
          <button class="btn btn-primary btn-sm" id="sh-search-btn">搜索</button>
          <button class="btn btn-glass btn-sm" id="sh-refresh-btn">${icon("refresh", 15)} 刷新</button>
          <button class="btn btn-primary btn-sm" id="sh-immersive-btn" hidden>${icon("expand", 15)} 沉浸 3D</button>
        </div>
      </header>
      <footer class="sh-player">
        <div class="sp-empty" id="sp-empty">
          <img src="./icon.png" alt="" class="sp-logo" />
          <div class="sp-empty-text"><b>3D 放映厅待机中</b><span>在星轨画廊选一张卡片就能开播，播放进度会实时同步到这条控制栏。</span></div>
          <div class="sp-chips"><span>Three.js 星轨画廊</span><span>曲面巨幕</span><span>本地代理播放</span></div>
        </div>
        <div class="sp-main" id="sp-main" hidden>
          <div class="sp-cover"><img id="sp-cover-img" alt="" /></div>
          <div class="sp-meta"><b id="sp-title">—</b><span id="sp-sub">—</span></div>
          <div class="sp-center">
            <div class="sp-controls">
              <button class="icon-btn" id="sp-prev" title="上一首 / 回到开头" aria-label="上一首">${icon("chevronLeft", 18)}</button>
              <button class="sp-play" id="sp-play" aria-label="播放 / 暂停">${icon("play", 20)}</button>
              <button class="icon-btn" id="sp-next" title="下一首" aria-label="下一首">${icon("chevronRight", 18)}</button>
            </div>
            <div class="sp-progress-row">
              <span id="sp-cur">00:00</span>
              <div class="sp-track" id="sp-track"><div class="sp-fill" id="sp-fill"></div></div>
              <span id="sp-dur">00:00</span>
            </div>
          </div>
          <div class="sp-right">
            <button class="icon-btn" id="sp-fav" title="收藏 / 取消收藏" aria-label="收藏">${icon("heart", 18)}</button>
            <button class="icon-btn" id="sp-ext" title="在 B 站网页打开" aria-label="在 B 站网页打开">${icon("external", 18)}</button>
          </div>
        </div>
      </footer>
    `;

    // 侧栏分区（先注入当前分区树；/api/categories 返回后会再次调用 setCategories 重建）
    this.sideCatsEl = this.root.querySelector("#sh-cats") as HTMLElement;
    this.renderCategories();

    this.titleEl = this.root.querySelector("#sh-title") as HTMLElement;
    this.subtitleEl = this.root.querySelector("#sh-subtitle") as HTMLElement;
    this.searchInput = this.root.querySelector("#sh-search-input") as HTMLInputElement;
    this.refreshBtn = this.root.querySelector("#sh-refresh-btn") as HTMLButtonElement;
    this.immersiveBtn = this.root.querySelector("#sh-immersive-btn") as HTMLButtonElement;
    this.watchBadge = this.root.querySelector("#sh-watch-badge") as HTMLElement;
    this.favCountEl = this.root.querySelector("#sh-fav-count") as HTMLElement;
    this.hisCountEl = this.root.querySelector("#sh-his-count") as HTMLElement;
    this.dlCountEl = this.root.querySelector("#sh-dl-count") as HTMLElement;

    this.spEmpty = this.root.querySelector("#sp-empty") as HTMLElement;
    this.spMain = this.root.querySelector("#sp-main") as HTMLElement;
    this.spCoverImg = this.root.querySelector("#sp-cover-img") as HTMLImageElement;
    this.spTitle = this.root.querySelector("#sp-title") as HTMLElement;
    this.spSub = this.root.querySelector("#sp-sub") as HTMLElement;
    this.spPlay = this.root.querySelector("#sp-play") as HTMLButtonElement;
    this.spFav = this.root.querySelector("#sp-fav") as HTMLButtonElement;
    this.spCur = this.root.querySelector("#sp-cur") as HTMLElement;
    this.spDur = this.root.querySelector("#sp-dur") as HTMLElement;
    this.spFill = this.root.querySelector("#sp-fill") as HTMLElement;
    this.spTrack = this.root.querySelector("#sp-track") as HTMLElement;

    // 导航 / 分区 / 主分区展开
    this.root.addEventListener("click", (ev) => {
      const target = ev.target as HTMLElement;
      const toggle = target.closest<HTMLElement>("[data-group-toggle]");
      if (toggle) {
        const gid = toggle.dataset.groupToggle || "";
        if (gid) this.toggleGroup(gid);
        return;
      }
      const el = target.closest<HTMLElement>("[data-nav],[data-cat]");
      if (!el) return;
      if (el.dataset.cat) {
        const id = el.dataset.cat;
        const groupId = el.dataset.group;
        if (groupId) {
          // 主分区标题：已选中且已展开时点击 = 收起；否则展开
          if (this.activePage === "explore" && this.activeCategory === id && this.expandedGroups.has(groupId)) {
            this.expandedGroups.delete(groupId);
            this.syncSidebar();
            return;
          }
          this.expandedGroups.add(groupId);
        } else if (el.dataset.parent) {
          this.expandedGroups.add(el.dataset.parent);
        }
        this.cb.onCategory(id);
        this.syncSidebar();
      } else if (el.dataset.nav) {
        this.cb.onNav(el.dataset.nav as ShellPage);
      }
    });

    // 搜索
    const submit = () => this.cb.onSearchSubmit(this.searchInput.value.trim());
    this.root.querySelector("#sh-search-btn")?.addEventListener("click", submit);
    this.searchInput.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") {
        ev.preventDefault();
        submit();
      }
      ev.stopPropagation();
    });
    this.refreshBtn.addEventListener("click", () => this.cb.onRefresh());
    this.immersiveBtn.addEventListener("click", () => this.cb.onImmersive());

    // 播放条
    const spPrev = this.right("#sp-prev");
    const spNext = this.right("#sp-next");
    const spExt = this.right("#sp-ext");
    spPrev?.addEventListener("click", () => this.cb.onPrev());
    this.spPlay.addEventListener("click", () => this.cb.onPlayToggle());
    spNext?.addEventListener("click", () => this.cb.onNext());
    this.spFav.addEventListener("click", () => this.cb.onFavoriteToggle());
    spExt?.addEventListener("click", () => this.cb.onOpenBili());
    this.spTrack.addEventListener("click", (ev) => {
      const rect = this.spTrack.getBoundingClientRect();
      if (rect.width <= 0) return;
      const f = Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width));
      this.cb.onSeekFraction(f);
    });

    // 面板事件（委托）
    this.panelRoot.addEventListener("click", (ev) => this.onPanelClick(ev));
    this.panelRoot.addEventListener("input", (ev) => {
      const t = ev.target as HTMLElement;
      if (t.id === "sh-sess-input") {
        this.sessDraft = (t as HTMLInputElement).value;
      } else if (t.id === "sh-dl-dir-input") {
        this.dlDirDraft = (t as HTMLInputElement).value;
      }
    });
    this.panelRoot.addEventListener("keydown", (ev) => {
      const target = ev.target as HTMLElement;
      const key = (ev as KeyboardEvent).key;
      if (target.id === "sh-sess-input") {
        ev.stopPropagation();
        if (key === "Enter") {
          ev.preventDefault();
          const btn = this.panelRoot.querySelector<HTMLElement>('[data-act="save-sess"]');
          btn?.click();
        }
      } else if (target.id === "sh-dl-dir-input") {
        ev.stopPropagation();
        if (key === "Enter") {
          ev.preventDefault();
          this.panelRoot.querySelector<HTMLElement>('[data-act="save-dl-dir"]')?.click();
        }
      }
    });
  }

  /** /api/categories 拉取完成后重建侧栏分区树（21 主分区 + 128 二级分区）。 */
  setCategories() {
    this.renderCategories();
  }

  private renderCategories() {
    if (!this.sideCatsEl) return;
    const groups = categoryGroups();
    this.sideCatsEl.innerHTML = groups
      .map((g) => {
        const ic = icon(categoryIconKey(g.id), 17);
        if (!g.subs || g.subs.length === 0) {
          return `<button class="sh-nav sh-cat" data-cat="${g.id}">${ic}<span>${escapeHtml(g.label)}</span></button>`;
        }
        const subs = g.subs
          .map(
            (s) =>
              `<button class="sh-nav sh-sub" data-cat="${s.id}" data-parent="${g.id}"><i class="sh-sub-dot"></i><span>${escapeHtml(s.label)}</span></button>`,
          )
          .join("");
        return `
          <div class="sh-zone" data-zone="${g.id}">
            <div class="sh-zone-row">
              <button class="sh-nav sh-cat sh-zone-head" data-cat="${g.id}" data-group="${g.id}">${ic}<span>${escapeHtml(g.label)}</span><em class="sh-zone-count">${g.subs.length}</em></button>
              <button class="sh-zone-toggle" data-group-toggle="${g.id}" aria-label="展开或收起${escapeHtml(g.label)}子分区" title="展开 / 收起子分区">${icon("chevronDown", 14)}</button>
            </div>
            <div class="sh-subs" data-subs="${g.id}" hidden>${subs}</div>
          </div>`;
      })
      .join("");
    const currentGroup = categoryGroupOf(this.activeCategory);
    if (currentGroup && currentGroup.subs.length > 0) this.expandedGroups.add(currentGroup.id);
    this.navBtns = Array.from(this.root.querySelectorAll<HTMLElement>(".sh-nav"));
    this.syncSidebar();
  }

  private toggleGroup(gid: string) {
    if (this.expandedGroups.has(gid)) this.expandedGroups.delete(gid);
    else this.expandedGroups.add(gid);
    this.syncSidebar();
  }

  /** 同步侧栏高亮与各主分区二级列表的展开状态（不重建 DOM，保持滚动位置）。 */
  private syncSidebar() {
    for (const g of categoryGroups()) {
      if (!g.subs || g.subs.length === 0) continue;
      const open = this.expandedGroups.has(g.id);
      const zone = this.sideCatsEl.querySelector<HTMLElement>(`.sh-zone[data-zone="${g.id}"]`);
      zone?.classList.toggle("open", open);
      const subs = this.sideCatsEl.querySelector<HTMLElement>(`.sh-subs[data-subs="${g.id}"]`);
      if (subs) subs.hidden = !open;
      const toggle = this.sideCatsEl.querySelector<HTMLElement>(`[data-group-toggle="${g.id}"]`);
      if (toggle) toggle.setAttribute("aria-expanded", open ? "true" : "false");
    }
    for (const btn of this.navBtns) {
      if (btn.dataset.nav) {
        btn.classList.toggle("active", btn.dataset.nav === this.activePage);
      } else if (btn.dataset.cat) {
        btn.classList.toggle("active", this.activePage === "explore" && btn.dataset.cat === this.activeCategory);
      }
    }
  }

  private right<T extends HTMLElement>(sel: string): T | null {
    return this.root.querySelector(sel) as T | null;
  }

  setSearchInputValue(value: string) {
    if (document.activeElement !== this.searchInput) this.searchInput.value = value;
  }

  focusSearch() {
    this.searchInput.focus();
    this.searchInput.select();
  }

  updateChrome(state: ChromeState) {
    document.documentElement.classList.toggle("immersive-shell", state.immersive);
    this.titleEl.textContent = state.title;
    this.subtitleEl.textContent = state.subtitle;
    this.activePage = state.page;
    this.activeCategory = state.category;
    if (state.page === "explore") {
      const group = categoryGroupOf(state.category);
      if (group && group.subs.length > 0) this.expandedGroups.add(group.id);
    }
    this.syncSidebar();
    this.favCountEl.textContent = String(state.favoritesCount);
    this.hisCountEl.textContent = String(state.historyCount);
    const dls = state.downloadsCount ?? 0;
    this.dlCountEl.hidden = dls <= 0;
    this.dlCountEl.textContent = String(dls);
    if (state.player.video) {
      this.watchBadge.hidden = false;
      this.watchBadge.textContent = state.player.playing ? "播放中" : "已载入";
    } else {
      this.watchBadge.hidden = true;
    }
    const showImmersive = state.page === "explore" || state.page === "watch";
    this.immersiveBtn.hidden = !showImmersive;
    this.immersiveBtn.innerHTML = `${icon(state.immersive ? "shrink" : "expand", 15)} ${state.immersive ? "退出沉浸" : "沉浸 3D"}`;
    this.updatePlayer(state.player);
  }

  updatePlayer(state: PlayerBarState) {
    const v = state.video;
    if (!v) {
      this.spMain.hidden = true;
      this.spEmpty.hidden = false;
      return;
    }
    this.spMain.hidden = false;
    this.spEmpty.hidden = true;
    if (this.lastCoverBvid !== v.bvid) {
      this.lastCoverBvid = v.bvid;
      this.spCoverImg.src = imgUrl(v.pic, 320, 180);
    }
    this.spTitle.textContent = v.title;
    this.spTitle.title = v.title;
    const status = state.error
      ? `播放受限 · ${state.error}`
      : state.ended
        ? `已播完 · ${state.quality || "高清 720P"}`
        : `${state.quality || "高清 720P"}${state.playing ? " · 正在 3D 放映厅播放" : " · 已暂停"}`;
    this.spSub.textContent = `UP · ${v.author || "未知"} · ${status}`;
    this.spPlay.innerHTML = icon(state.playing ? "pause" : state.ended ? "replay" : "play", 20);
    this.spFav.innerHTML = icon(state.favorite ? "heartFill" : "heart", 18);
    this.spFav.classList.toggle("active", state.favorite);
    this.spCur.textContent = formatTime(state.time);
    this.spDur.textContent = formatTime(state.duration || v.duration || 0);
    const frac = state.duration > 0 ? Math.max(0, Math.min(1, state.time / state.duration)) : 0;
    this.spFill.style.width = `${(frac * 100).toFixed(2)}%`;
  }

  // ------------------------------------------------------------------
  // 面板框架
  // ------------------------------------------------------------------

  private openPanel(page: ShellPage, html: string) {
    this.panelOpen = true;
    this.panelPage = page;
    this.panelRoot.hidden = false;
    this.panelRoot.classList.add("open");
    this.panelRoot.dataset.page = page;
    this.panelRoot.innerHTML = `<div class="panel-inner">${html}</div>`;
    this.panelRoot.scrollTop = 0;
  }

  closePanel() {
    this.panelOpen = false;
    this.panelRoot.hidden = true;
    this.panelRoot.classList.remove("open");
    this.panelRoot.innerHTML = "";
    this.resetConfirm(false);
    this.lastSearch = null;
    this.lastFavs = null;
    this.lastHistory = null;
    this.lastSettings = null;
    this.lastDownloads = null;
    this.dlDirDraft = "";
    this.panelCards.clear();
    this.panelResume.clear();
  }

  isPanelOpen(): boolean {
    return this.panelOpen;
  }

  private resetConfirm(rerender = true) {
    if (this.confirmTimer !== null) {
      window.clearTimeout(this.confirmTimer);
      this.confirmTimer = null;
    }
    const had = this.confirmClear !== null;
    this.confirmClear = null;
    if (had && rerender && this.panelOpen) this.refreshPanel();
  }

  private refreshPanel() {
    if (!this.panelOpen) return;
    switch (this.panelPage) {
      case "search":
        if (this.lastSearch) this.renderSearch(this.lastSearch);
        break;
      case "favorites":
        if (this.lastFavs) this.renderFavorites(this.lastFavs);
        break;
      case "history":
        if (this.lastHistory) this.renderHistory(this.lastHistory);
        break;
      case "settings":
        if (this.lastSettings) this.renderSettings(this.lastSettings);
        break;
      case "downloads":
        if (this.lastDownloads) this.renderDownloads(this.lastDownloads);
        break;
      default:
        break;
    }
  }

  private panelHead(title: string, subtitle: string, actions = ""): string {
    return `
      <div class="panel-head">
        <div class="panel-head-text"><h2>${title}</h2><p>${subtitle}</p></div>
        <div class="panel-head-actions">${actions}<button class="icon-btn glass" data-act="close" title="返回舞台（Esc）" aria-label="关闭面板">${icon("close", 18)}</button></div>
      </div>`;
  }

  private thumbHtml(pic: string): string {
    const src = pic ? imgUrl(pic, 320, 180) : "";
    return `<div class="p-thumb">${src ? `<img src="${escapeHtml(src)}" loading="lazy" alt="" onerror="this.style.display='none'" />` : ""}${icon("play", 22, "p-thumb-ic")}</div>`;
  }

  // ------------------------------------------------------------------
  // 搜索面板
  // ------------------------------------------------------------------

  renderSearch(data: SearchPanelData) {
    this.lastSearch = data;
    this.resetConfirm(false);
    this.panelCards.clear();
    this.panelResume.clear();
    this.panelOrigin = "search";
    const kw = data.keyword.trim();
    let html = "";
    if (!kw) {
      html = `
        ${this.panelHead("搜索", "输入关键词，搜索整个 B 站（WBI 签名接口）")}
        <div class="panel-empty hero">
          <div class="hero-orb">${icon("search", 42)}</div>
          <b>搜索整个 B 站</b>
          <span>在顶栏输入关键词后回车；也可以从下面的快捷搜索开始。</span>
          <div class="quick-grid">
            ${QUICK_SEARCHES.map((q) => `<button class="quick-chip" data-act="quick" data-q="${escapeHtml(q)}">${icon("sparkles", 14)} ${escapeHtml(q)}</button>`).join("")}
          </div>
        </div>`;
    } else if (data.loading) {
      html = `
        ${this.panelHead(`“${escapeHtml(truncate(kw, 24))}”`, "正在搜索 B 站…")}
        <div class="panel-empty hero"><div class="spinner"></div><b>正在搜索…</b><span>首次搜索会先获取匿名指纹与 WBI 密钥，随后秒级返回。</span></div>`;
    } else if (data.error) {
      html = `
        ${this.panelHead(`“${escapeHtml(truncate(kw, 24))}”`, "搜索失败")}
        <div class="panel-empty hero error-card">
          <div class="err-badge">!</div>
          <b>搜索失败</b><span>${escapeHtml(data.error)}</span>
          <button class="btn btn-primary btn-sm" data-act="retry-search">${icon("refresh", 15)} 重试</button>
        </div>`;
    } else if (!data.resp || data.resp.items.length === 0) {
      html = `
        ${this.panelHead(`“${escapeHtml(truncate(kw, 24))}”`, "没有找到相关视频")}
        <div class="panel-empty hero"><div class="hero-orb">${icon("film", 36)}</div><b>没有找到相关视频</b><span>换一个更短或更常见的关键词试试。</span><button class="btn btn-glass btn-sm" data-act="goto-explore">${icon("compass", 15)} 回星轨画廊</button></div>`;
    } else {
      const resp = data.resp;
      const list = resp.items
        .map((v) => {
          this.panelCards.set(v.bvid, v);
          return `
            <div class="p-row">
              ${this.thumbHtml(v.pic)}
              <div class="p-info">
                <div class="p-title">${escapeHtml(v.title)}</div>
                <div class="p-meta"><span>UP · ${escapeHtml(v.author)}</span><span>${formatCount(v.view)} 播放</span>${v.danmaku ? `<span>${formatCount(v.danmaku)} 弹幕</span>` : ""}<span>${formatDuration(v.duration)}</span>${v.tname ? `<span class="mini-tag">${escapeHtml(v.tname)}</span>` : ""}</div>
                <div class="p-desc">${escapeHtml(truncate((v.desc || v.rcmd_reason || v.bvid).replace(/\s+/g, " "), 78))}</div>
              </div>
              <button class="btn btn-primary btn-sm" data-act="play" data-bvid="${escapeHtml(v.bvid)}">${icon("play", 15)} 3D 播放</button>
            </div>`;
        })
        .join("");
      const cur = Math.max(1, resp.page || data.page);
      const pages = Math.max(1, resp.pages || 1);
      const pager = `
        <button class="btn btn-glass btn-sm" data-act="page" data-page="${cur - 1}" ${cur <= 1 ? "disabled" : ""}>${icon("chevronLeft", 15)} 上一页</button>
        <span class="page-ind">${cur} / ${pages}</span>
        <button class="btn btn-glass btn-sm" data-act="page" data-page="${cur + 1}" ${cur >= pages ? "disabled" : ""}>下一页 ${icon("chevronRight", 15)}</button>`;
      html = `
        ${this.panelHead(`“${escapeHtml(truncate(kw, 24))}” 的搜索结果`, `共约 ${formatCount(resp.total)} 个结果 · 第 ${cur} / ${pages} 页 · WBI 搜索`, pager)}
        <div class="p-list">${list}</div>`;
    }
    this.openPanel("search", html);
  }

  // ------------------------------------------------------------------
  // 收藏面板
  // ------------------------------------------------------------------

  renderFavorites(items: VideoCard[]) {
    this.lastFavs = items;
    this.panelCards.clear();
    this.panelResume.clear();
    this.panelOrigin = "favorites";
    let html = "";
    if (items.length === 0) {
      this.resetConfirm(false);
      html = `
        ${this.panelHead("我的收藏", "0 个视频 · 保存在本机")}
        <div class="panel-empty hero">
          <div class="hero-orb pink">${icon("heart", 40)}</div>
          <b>收藏夹还是空的</b><span>在 3D 放映厅点击 ♥，或在搜索 / 历史页收藏喜欢的视频，下次直接从这里开播。</span>
          <button class="btn btn-primary btn-sm" data-act="goto-explore">${icon("compass", 15)} 去星轨画廊看看</button>
        </div>`;
    } else {
      const list = items
        .map((v) => {
          this.panelCards.set(v.bvid, v);
          return `
            <div class="p-row">
              ${this.thumbHtml(v.pic)}
              <div class="p-info">
                <div class="p-title">${escapeHtml(v.title)}</div>
                <div class="p-meta"><span>UP · ${escapeHtml(v.author)}</span><span>${formatCount(v.view)} 播放</span><span>${formatDuration(v.duration)}</span>${v.tname ? `<span class="mini-tag">${escapeHtml(v.tname)}</span>` : ""}</div>
                <div class="p-desc">BVID ${escapeHtml(v.bvid)} · 收藏于本地，重启后仍在</div>
              </div>
              <button class="btn btn-primary btn-sm" data-act="play" data-bvid="${escapeHtml(v.bvid)}">${icon("play", 15)} 3D 播放</button>
              <button class="icon-btn ghost" data-act="remove-fav" data-bvid="${escapeHtml(v.bvid)}" title="取消收藏" aria-label="取消收藏">${icon("trash", 17)}</button>
            </div>`;
        })
        .join("");
      const clearLabel = this.confirmClear === "favorites" ? "再次点击确认清空" : "清空收藏";
      html = `
        ${this.panelHead("我的收藏", `${items.length} 个视频 · 保存在本机，应用重启后仍在`, `<button class="btn btn-glass btn-sm danger" data-act="clear-fav">${icon("trash", 15)} ${clearLabel}</button>`)}
        <div class="p-list">${list}</div>`;
    }
    this.openPanel("favorites", html);
  }

  // ------------------------------------------------------------------
  // 历史面板
  // ------------------------------------------------------------------

  renderHistory(items: HistoryItem[]) {
    this.lastHistory = items;
    this.panelCards.clear();
    this.panelResume.clear();
    this.panelOrigin = "history";
    let html = "";
    if (items.length === 0) {
      this.resetConfirm(false);
      html = `
        ${this.panelHead("观看历史", "0 条观看记录 · 最多保留 60 条")}
        <div class="panel-empty hero">
          <div class="hero-orb cyan">${icon("clock", 40)}</div>
          <b>还没有观看记录</b><span>去星轨画廊挑一个视频，看过的内容与进度会自动出现在这里。</span>
          <button class="btn btn-primary btn-sm" data-act="goto-explore">${icon("compass", 15)} 去星轨画廊看看</button>
        </div>`;
    } else {
      const list = items
        .map((h) => {
          const v = h.video;
          this.panelCards.set(v.bvid, v);
          const nearEnd = h.duration > 0 && h.progress >= h.duration - 5 && h.progress > 0;
          const resume = nearEnd ? 0 : h.progress;
          this.panelResume.set(v.bvid, resume);
          const frac = h.duration > 0 ? Math.max(0, Math.min(1, h.progress / h.duration)) : 0;
          const label = nearEnd ? "重新播放" : "继续播放";
          return `
            <div class="p-row">
              ${this.thumbHtml(v.pic)}
              <div class="p-info">
                <div class="p-title">${escapeHtml(v.title)}</div>
                <div class="p-meta"><span>UP · ${escapeHtml(v.author)}</span><span>${formatCount(v.view)} 播放</span><span>${formatDate(h.watched_at)}观看</span></div>
                <div class="h-progress"><div class="h-bar"><div class="h-fill" style="width:${(frac * 100).toFixed(1)}%"></div></div><span>已观看 ${(frac * 100).toFixed(0)}% · ${formatTime(h.progress)} / ${formatTime(h.duration)}</span></div>
              </div>
              <button class="btn btn-primary btn-sm" data-act="play" data-bvid="${escapeHtml(v.bvid)}">${icon("play", 15)} ${label}</button>
              <button class="icon-btn ghost" data-act="remove-history" data-bvid="${escapeHtml(v.bvid)}" title="删除这条记录" aria-label="删除这条记录">${icon("close", 17)}</button>
            </div>`;
        })
        .join("");
      const clearLabel = this.confirmClear === "history" ? "再次点击确认清空" : "清空历史";
      html = `
        ${this.panelHead("观看历史", `${items.length} 条记录 · 最多保留 60 条；进度由 3D 放映厅实时回传`, `<button class="btn btn-glass btn-sm danger" data-act="clear-history">${icon("trash", 15)} ${clearLabel}</button>`)}
        <div class="p-list">${list}</div>`;
    }
    this.openPanel("history", html);
  }

  // ------------------------------------------------------------------
  // 设置面板
  // ------------------------------------------------------------------

  // ------------------------------------------------------------------
  // 下载管理面板
  // ------------------------------------------------------------------

  renderDownloads(data: DownloadsPayload) {
    this.lastDownloads = data;
    this.resetConfirm(false);
    const items = data.items || [];
    const activeCount = items.filter((j) => ["queued", "resolving", "downloading", "merging"].includes(j.status)).length;
    const dirText = data.dir || data.defaultDir || "data/downloads";
    const cards = items
      .slice()
      .sort((a, b) => (b.created_at || 0) - (a.created_at || 0))
      .map((j) => this.dlJobCard(j))
      .join("");
    const body =
      items.length === 0
        ? `<div class="panel-empty hero">
            <div class="hero-orb">${icon("download", 42)}</div>
            <b>还没有下载任务</b>
            <span>在 3D 放映厅右上角点击“下载”按钮，即可选择清晰度并把视频保存到本地。${data.ffmpeg ? "已检测到 ffmpeg，支持 DASH 音视频合流。" : "当前未检测到 ffmpeg：仅支持单文件 MP4 直下。"}</span>
            <button class="btn btn-glass btn-sm" data-act="goto-explore">${icon("compass", 15)} 去星轨画廊挑视频</button>
          </div>`
        : `<div class="dlm-list">${cards}</div>`;
    const html = `
      ${this.panelHead(
        "下载管理",
        `${items.length} 个任务${activeCount ? ` · ${activeCount} 个进行中` : ""} · ${data.ffmpeg ? "支持 DASH 音视频合流" : "未检测到 ffmpeg（仅单文件直下）"}`,
        `<button class="btn btn-glass btn-sm" data-act="dl-refresh">${icon("refresh", 15)} 刷新</button><button class="btn btn-glass btn-sm" data-act="dl-open-dir">${icon("folder", 15)} 打开下载文件夹</button>`,
      )}
      <div class="dlm-dir-bar"><span>保存目录</span><b class="mono">${escapeHtml(dirText)}</b>${data.ffmpeg ? `<span class="pill ok">ffmpeg 已就绪</span>` : `<span class="pill warn">缺少 ffmpeg</span>`}</div>
      ${body}`;
    this.openPanel("downloads", html);
  }

  private dlJobCard(j: DownloadJob): string {
    const active = ["queued", "resolving", "downloading", "merging"].includes(j.status);
    const pct = Math.max(0, Math.min(100, Math.round((j.progress || 0) * 100)));
    const statusText = j.status === "done" ? "已完成" : j.status === "error" ? "下载失败" : j.status === "canceled" ? "已取消" : j.phase || "等待中";
    const badges = [
      j.hdr ? `<span class="q-badge hdr">HDR</span>` : "",
      j.dolby_vision ? `<span class="q-badge hdr">杜比视界</span>` : "",
      j.needs_merge ? `<span class="q-badge">DASH 合流</span>` : "",
      j.auto ? `<span class="q-badge">自动</span>` : "",
    ].join("");
    const bytes = j.total > 0 ? `${formatBytes(j.downloaded)} / ${formatBytes(j.total)}` : j.downloaded > 0 ? formatBytes(j.downloaded) : "";
    const speed = active && j.speed > 0 ? ` · ${formatSpeed(j.speed)}` : "";
    const confirming = this.confirmClear === "download-file" && this.confirmId === j.id;
    let actions = "";
    if (active) {
      actions += `<button class="btn btn-glass btn-sm" data-act="dl-action" data-op="cancel" data-id="${escapeHtml(j.id)}">取消下载</button>`;
    } else if (j.status === "error" || j.status === "canceled") {
      actions += `<button class="btn btn-primary btn-sm" data-act="dl-action" data-op="retry" data-id="${escapeHtml(j.id)}">${icon("refresh", 14)} 重试</button>`;
    }
    if (j.status === "done") {
      actions += `<button class="btn btn-primary btn-sm" data-act="dl-action" data-op="reveal" data-id="${escapeHtml(j.id)}">${icon("folder", 14)} 打开位置</button>`;
    }
    if (!active) {
      actions += `<button class="btn btn-glass btn-sm" data-act="dl-action" data-op="remove" data-id="${escapeHtml(j.id)}">移除记录</button>`;
      if (j.status === "done") {
        actions += `<button class="btn btn-danger btn-sm${confirming ? " confirming" : ""}" data-act="dl-file-del" data-id="${escapeHtml(j.id)}">${icon("trash", 14)} ${confirming ? "再次点击确认删除文件" : "删除本地文件"}</button>`;
      }
    }
    const cover = j.cover ? `<img class="dlm-cover" src="${escapeHtml(imgUrl(j.cover, 240, 136))}" alt="" loading="lazy" onerror="this.style.display='none'" />` : `<div class="dlm-cover placeholder">${icon("video", 26)}</div>`;
    return `<div class="dlm-card ${escapeHtml(j.status)}">
      ${cover}
      <div class="dlm-info">
        <div class="dlm-title-row">
          <b class="dlm-title" title="${escapeHtml(j.title)}">${escapeHtml(j.title || j.bvid)}</b>
          <span class="dlm-q">${escapeHtml(j.quality_label || `qn${j.qn}`)} ${badges}</span>
        </div>
        <div class="dlm-meta">${escapeHtml(j.author || "未知 UP")} · ${escapeHtml(j.bvid)} · ${j.status === "done" ? "100%" : `${pct}%`} · ${escapeHtml(statusText)}${bytes ? ` · ${bytes}` : ""}${speed}</div>
        <div class="dlm-bar"><i style="width:${j.status === "done" ? 100 : pct}%"></i></div>
        ${j.error ? `<div class="dlm-err">${escapeHtml(j.error)}</div>` : ""}
        ${j.note ? `<div class="dlm-note">${escapeHtml(j.note)}</div>` : ""}
        ${j.status === "done" && j.file_name ? `<div class="dlm-file"><span>成片文件</span><b title="${escapeHtml(j.file_path)}">${escapeHtml(j.file_name)}</b></div>` : ""}
        <div class="dlm-actions">${actions}</div>
      </div>
    </div>`;
  }

  renderSettings(data: { settings: PublicSettings; account: AccountInfo; dataDir: string; version: string }) {
    this.lastSettings = data;
    this.resetConfirm(false);
    const { settings, account, dataDir, version } = data;
    const qualityLabel = (q: string) => (q === "high" ? "极致画质" : q === "low" ? "省电" : "均衡");
    const qualities = ["high", "balanced", "low"] as const;
    const sessLine = settings.sessdata_set
      ? `当前已保存 SESSDATA（尾号 ••••${escapeHtml(settings.sessdata_tail)}），随时可以替换或清除。`
      : "当前未保存 SESSDATA。获取方式：浏览器登录 bilibili.com → 开发者工具 → Application → Cookies → 复制 SESSDATA。拖到下方可解锁登录态画质。";
    const html = `
      ${this.panelHead("设置", "账号登录态、3D 舞台渲染、视频清晰度与弹幕偏好、本地数据目录")}
      <div class="set-grid">
        <section class="set-card">
          <div class="set-card-head"><h3>账号与登录态</h3>${account.logged_in ? `<span class="pill ok">已登录 · Lv.${account.level}</span>` : `<span class="pill warn">匿名访问</span>`}</div>
          ${
            account.logged_in
              ? `<div class="set-account"><div class="avatar">${escapeHtml((account.uname || "B").slice(0, 1))}</div><div><b>${escapeHtml(account.uname)}（UID ${account.mid}）</b><span>SESSDATA 已生效，3D 放映厅会使用你的账号请求视频流。</span></div></div>`
              : `<p class="set-p">未登录也能浏览热门 / 排行、搜索和 720P 播放；填入 SESSDATA 后可解锁更高画质与账号相关内容。</p>`
          }
          <div class="set-row-inline">
            <input id="sh-sess-input" class="text-input" type="password" placeholder="粘贴浏览器 Cookie 中的 SESSDATA" autocomplete="off" value="${escapeHtml(this.sessDraft)}" />
            <button class="btn btn-primary btn-sm" data-act="save-sess">${icon("check", 15)} 保存登录态</button>
            <button class="btn btn-glass btn-sm" data-act="clear-sess">${icon("close", 15)} 清除</button>
          </div>
          <p class="set-note">${sessLine}</p>
        </section>

        <section class="set-card">
          <div class="set-card-head"><h3>3D 舞台</h3><span class="pill ok"><span class="live-dot"></span> 独立网页版在线</span></div>
          <div class="set-row">
            <div><b>渲染画质</b><span>控制 Three.js 像素比、粒子密度与画面细节；修改后即时生效并写入 state.json。</span></div>
            <div class="seg">${qualities.map((q) => `<button class="seg-btn ${settings.stage_quality === q ? "active" : ""}" data-act="quality" data-value="${q}">${qualityLabel(q)}</button>`).join("")}</div>
          </div>
          <div class="set-row">
            <div><b>舞台炫光</b><span>关闭后停用 Bloom 辉光后处理与银幕 / 小电视背后的光晕，保留粒子、光束与画质档位；画面更干净、更省 GPU。放映厅底部控制条也有「炫光」快捷开关。</span></div>
            <button class="switch ${settings.stage_glow !== false ? "on" : ""}" data-act="toggle" data-key="stage_glow" data-value="${settings.stage_glow !== false ? "false" : "true"}" aria-label="舞台炫光"><span class="knob"></span></button>
          </div>
          <div class="set-row">
            <div><b>自动环绕星轨</b><span>无操作时每 5 秒把下一张卡片转到画廊中央。</span></div>
            <button class="switch ${settings.auto_rotate ? "on" : ""}" data-act="toggle" data-key="auto_rotate" data-value="${settings.auto_rotate ? "false" : "true"}" aria-label="自动环绕星轨"><span class="knob"></span></button>
          </div>
          <div class="set-row">
            <div><b>默认音量</b><span>放映厅内也可用音量条或 ↑ ↓ 调整。</span></div>
            <span class="pill">${Math.round(settings.volume * 100)}%</span>
          </div>
        </section>

        <section class="set-card wide">
          <div class="set-card-head"><h3>播放与弹幕</h3><span class="pill ok">即时生效</span></div>
          <div class="set-row">
            <div><b>视频清晰度</b><span>放映厅顶部标签也可随时切换；自动由 B 站返回当前可得的最高档，完整 PGC 剧集匿名通常仅 360P。</span></div>
            <div class="seg">${(
              [
                ["auto", "自动"],
                ["1080", "1080P"],
                ["720", "720P"],
                ["480", "480P"],
                ["360", "360P"],
              ] as const
            )
              .map(
                ([v, label]) =>
                  `<button class="seg-btn ${settings.video_quality === v ? "active" : ""}" data-act="set-pref" data-key="video_quality" data-type="string" data-value="${v}">${label}</button>`,
              )
              .join("")}</div>
          </div>
          <div class="set-row">
            <div><b>3D 放映厅弹幕</b><span>把热门评论做成漂浮在曲面巨幕前的弹幕层（放映厅内按 D 快速开关）。</span></div>
            <button class="switch ${settings.danmaku ? "on" : ""}" data-act="toggle" data-key="danmaku" data-value="${settings.danmaku ? "false" : "true"}" aria-label="3D 放映厅弹幕"><span class="knob"></span></button>
          </div>
          <div class="set-row">
            <div><b>弹幕不透明度</b><span>弹幕文字的不透明程度，避免过亮遮挡画面。</span></div>
            <div class="seg">${DANMAKU_OPACITY_OPTIONS.map(
              (v) =>
                `<button class="seg-btn ${Math.abs(settings.danmaku_opacity - v) < 0.03 ? "active" : ""}" data-act="set-pref" data-key="danmaku_opacity" data-type="number" data-value="${v}">${Math.round(v * 100)}%</button>`,
            ).join("")}</div>
          </div>
          <div class="set-row">
            <div><b>弹幕字号</b><span>控制弹幕文字大小，小 / 中 / 大 / 特大。</span></div>
            <div class="seg">${(
              [
                [0.8, "小"],
                [1.0, "中"],
                [1.25, "大"],
                [1.5, "特大"],
              ] as const
            )
              .map(
                ([v, label]) =>
                  `<button class="seg-btn ${Math.abs(settings.danmaku_scale - v) < 0.03 ? "active" : ""}" data-act="set-pref" data-key="danmaku_scale" data-type="number" data-value="${v}">${label}</button>`,
              )
              .join("")}</div>
          </div>
          <div class="set-row">
            <div><b>弹幕速度</b><span>控制弹幕从右向左滚动的快慢。</span></div>
            <div class="seg">${(
              [
                [0.7, "慢"],
                [1.0, "标准"],
                [1.4, "快"],
              ] as const
            )
              .map(
                ([v, label]) =>
                  `<button class="seg-btn ${Math.abs(settings.danmaku_speed - v) < 0.03 ? "active" : ""}" data-act="set-pref" data-key="danmaku_speed" data-type="number" data-value="${v}">${label}</button>`,
              )
              .join("")}</div>
          </div>
          <div class="set-row">
            <div><b>弹幕密度</b><span>稀疏 / 标准 / 密集，调整同屏弹幕数量与投放间隔。</span></div>
            <div class="seg">${DANMAKU_DENSITY_OPTIONS.map(
              (o) =>
                `<button class="seg-btn ${settings.danmaku_density === o.value ? "active" : ""}" data-act="set-pref" data-key="danmaku_density" data-type="string" data-value="${o.value}">${escapeHtml(o.label)}</button>`,
            ).join("")}</div>
          </div>
          <div class="set-row">
            <div><b>弹幕显示区域</b><span>全屏铺满弹幕层，或只显示在上半屏。</span></div>
            <div class="seg">${DANMAKU_AREA_OPTIONS.map(
              (o) =>
                `<button class="seg-btn ${settings.danmaku_area === o.value ? "active" : ""}" data-act="set-pref" data-key="danmaku_area" data-type="string" data-value="${o.value}">${escapeHtml(o.label)}</button>`,
            ).join("")}</div>
          </div>
        </section>

        <section class="set-card wide">
          <div class="set-card-head"><h3>下载与本地文件</h3><span class="pill ${settings.download_dir ? "ok" : ""}">${settings.download_dir ? "自定义目录" : "默认目录 · data/downloads"}</span></div>
          <div class="set-row-inline">
            <input id="sh-dl-dir-input" class="text-input" type="text" placeholder="留空使用默认目录 data/downloads；可填写任意本机绝对路径，如 D:\\Videos\\BiliStage" autocomplete="off" value="${escapeHtml(this.dlDirDraft || settings.download_dir || "")}" />
            <button class="btn btn-primary btn-sm" data-act="save-dl-dir">${icon("check", 15)} 保存目录</button>
            <button class="btn btn-glass btn-sm" data-act="reset-dl-dir">${icon("refresh", 15)} 恢复默认</button>
            <button class="btn btn-glass btn-sm" data-act="dl-open-dir">${icon("folder", 15)} 打开当前目录</button>
          </div>
          <p class="set-note">下载的视频统一保存到这里；同一视频的同档位任务会复用，支持 Range 断点续传。DASH 清晰度需要 ffmpeg 合流，未检测到 ffmpeg 时自动改用单文件 MP4 直下。</p>
        </section>

        <section class="set-card">
          <div class="set-card-head"><h3>关于 BiliStage</h3></div>
          <div class="about-row"><span>版本</span><b>v${escapeHtml(version || "1.6.0")} · BiliStage 哔哩星幕</b></div>
          <div class="about-row"><span>技术栈</span><b>Rust 2024 · CPUI 0.4.3（原生壳）· Vite 8 · Three.js r188 · WebView2</b></div>
          <div class="about-row"><span>独立网页版</span><b>由同一个 Rust 本地服务托管，浏览器里同样可以体验完整的 3D 星轨画廊与曲面放映厅。</b></div>
          <div class="about-row"><span>数据目录</span><b class="mono">${escapeHtml(dataDir || "—")}</b></div>
          <div class="about-row"><span>隐私与缓存</span><b>收藏、历史、设置仅保存在本机 state.json；图片与视频流经本地 127.0.0.1 代理并携带 B 站 Referer。</b></div>
        </section>
      </div>`;
    this.openPanel("settings", html);
  }

  // ------------------------------------------------------------------
  // 面板事件
  // ------------------------------------------------------------------

  private onPanelClick(ev: Event) {
    const target = ev.target as HTMLElement;
    const el = target.closest<HTMLElement>("[data-act]");
    if (!el || !this.panelRoot.contains(el)) return;
    const act = el.dataset.act || "";
    switch (act) {
      case "close":
        this.cb.onClosePanel();
        break;
      case "retry-search":
        this.cb.onRetrySearch();
        break;
      case "page": {
        const p = Number(el.dataset.page);
        if (Number.isFinite(p) && p >= 1) this.cb.onSearchPage(p);
        break;
      }
      case "quick": {
        const q = el.dataset.q || "";
        this.cb.onQuickSearch(q);
        break;
      }
      case "goto-explore":
        this.cb.onGoExplore();
        break;
      case "play": {
        const bvid = el.dataset.bvid || "";
        const card = this.panelCards.get(bvid);
        if (card) {
          const resume = this.panelResume.get(bvid);
          this.cb.onPlayCard(card, this.panelOrigin, resume);
        }
        break;
      }
      case "remove-fav": {
        const bvid = el.dataset.bvid || "";
        const card = this.panelCards.get(bvid);
        if (card) this.resetConfirm(false);
        this.cb.onRemoveFavorite(card as VideoCard);
        break;
      }
      case "clear-fav":
        this.handleClearConfirm("favorites", () => this.cb.onClearFavorites());
        break;
      case "remove-history": {
        const bvid = el.dataset.bvid || "";
        this.resetConfirm(false);
        this.cb.onRemoveHistory(bvid);
        break;
      }
      case "clear-history":
        this.handleClearConfirm("history", () => this.cb.onClearHistory());
        break;
      case "save-sess": {
        const input = this.panelRoot.querySelector<HTMLInputElement>("#sh-sess-input");
        const value = (input?.value || "").trim();
        this.sessDraft = "";
        this.cb.onSaveSessdata(value);
        break;
      }
      case "clear-sess":
        this.sessDraft = "";
        this.cb.onClearSessdata();
        break;
      case "save-dl-dir": {
        const input = this.panelRoot.querySelector<HTMLInputElement>("#sh-dl-dir-input");
        const value = (input?.value || "").trim();
        this.dlDirDraft = "";
        this.cb.onSettingsPatch({ download_dir: value });
        break;
      }
      case "reset-dl-dir":
        this.dlDirDraft = "";
        this.cb.onSettingsPatch({ download_dir: "" });
        break;
      case "dl-refresh":
        this.cb.onRefreshDownloads();
        break;
      case "dl-open-dir":
        this.cb.onDownloadAction("open-dir");
        break;
      case "dl-action": {
        const op = el.dataset.op || "";
        const id = el.dataset.id || undefined;
        if (op) this.cb.onDownloadAction(op, id);
        break;
      }
      case "dl-file-del": {
        const id = el.dataset.id || "";
        if (!id) break;
        if (this.confirmClear === "download-file" && this.confirmId === id) {
          this.resetConfirm(false);
          this.cb.onDownloadAction("remove-file", id);
        } else {
          this.handleDlFileConfirm(id);
        }
        break;
      }
      case "quality": {
        const v = el.dataset.value || "balanced";
        this.cb.onSettingsPatch({ stage_quality: v });
        break;
      }
      case "toggle": {
        const key = el.dataset.key;
        const value = el.dataset.value === "true";
        if (key === "auto_rotate") this.cb.onSettingsPatch({ auto_rotate: value });
        else if (key === "stage_glow") this.cb.onSettingsPatch({ stage_glow: value });
        else if (key === "danmaku") this.cb.onSettingsPatch({ danmaku: value });
        break;
      }
      case "set-pref": {
        const key = el.dataset.key || "";
        const raw = el.dataset.value || "";
        const val: string | number = el.dataset.type === "number" ? Number(raw) : raw;
        if (key === "video_quality") this.cb.onSettingsPatch({ video_quality: String(val) });
        else if (key === "danmaku_opacity") this.cb.onSettingsPatch({ danmaku_opacity: Number(val) });
        else if (key === "danmaku_scale") this.cb.onSettingsPatch({ danmaku_scale: Number(val) });
        else if (key === "danmaku_speed") this.cb.onSettingsPatch({ danmaku_speed: Number(val) });
        else if (key === "danmaku_density") this.cb.onSettingsPatch({ danmaku_density: String(val) });
        else if (key === "danmaku_area") this.cb.onSettingsPatch({ danmaku_area: String(val) });
        break;
      }
      default:
        break;
    }
  }

  private handleDlFileConfirm(id: string) {
    this.confirmClear = "download-file";
    this.confirmId = id;
    if (this.confirmTimer !== null) window.clearTimeout(this.confirmTimer);
    this.confirmTimer = window.setTimeout(() => {
      this.confirmClear = null;
      this.confirmId = "";
      this.confirmTimer = null;
      this.refreshPanel();
    }, 3600);
    this.refreshPanel();
  }

  private handleClearConfirm(kind: "favorites" | "history", confirm: () => void) {
    if (this.confirmClear === kind) {
      this.resetConfirm(false);
      confirm();
      return;
    }
    this.confirmClear = kind;
    if (this.confirmTimer !== null) window.clearTimeout(this.confirmTimer);
    this.confirmTimer = window.setTimeout(() => {
      this.confirmClear = null;
      this.confirmTimer = null;
      this.refreshPanel();
    }, 3600);
    this.refreshPanel();
  }
}