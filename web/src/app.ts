import { api, WsClient, wsUrl } from "./api";
import { DanmakuController } from "./danmaku";
import { isLiveMseSupported } from "./mse";
import { CinemaScene } from "./three/CinemaScene";
import { StageEngine } from "./three/engine";
import { ExploreScene } from "./three/ExploreScene";
import { CinemaOverlay, ExploreOverlay, type DownloadQualityItem, type QualityMenuItem } from "./ui/overlay";
import { StandaloneShell, type PlayerBarState, type ShellPage } from "./ui/shell";
import {
  categoryBlurb,
  categoryLabel,
  formatBytes,
  formatSpeed,
  isKnownCategory,
  normalizeDanmakuSettings,
  normalizeQuality,
  normalizeQualityPref,
  qualityPrefForQn,
  qualityShortForQn,
  qualitySlugForQn,
  setCategoryGroups,
  truncate,
  type AccountInfo,
  type DanmakuSettings,
  type DownloadJob,
  type DownloadsResponse,
  type FeedResponse,
  type HistoryItem,
  type MergeProgress,
  type PlaybackState,
  type PlayInfo,
  type PublicSettings,
  type SearchResponse,
  type SettingsPatch,
  type StateSnapshot,
  type VideoCard,
} from "./types";

function mergeCard(base: VideoCard, detail: VideoCard | null | undefined, cid?: number | null): VideoCard {
  if (!detail) {
    return { ...base, cid: cid ?? base.cid ?? null };
  }
  const merged: VideoCard = {
    ...base,
    ...detail,
    bvid: base.bvid || detail.bvid,
    cid: cid || detail.cid || base.cid || null,
  };
  if (!merged.title) merged.title = base.title;
  if (!merged.pic) merged.pic = base.pic;
  if (!merged.author) merged.author = base.author;
  if (!merged.desc) merged.desc = detail.desc || base.desc;
  if (!merged.duration) merged.duration = base.duration;
  if (!merged.tname) merged.tname = base.tname;
  if (!merged.tid) merged.tid = base.tid;
  if (!merged.aid) merged.aid = base.aid;
  return merged;
}

const DEFAULT_SETTINGS: PublicSettings = {
  sessdata_set: false,
  sessdata_tail: "",
  stage_quality: "balanced",
  stage_glow: true,
  auto_rotate: true,
  danmaku: true,
  volume: 0.85,
  video_quality: "auto",
  danmaku_opacity: 0.85,
  danmaku_scale: 1.0,
  danmaku_speed: 1.0,
  danmaku_density: "normal",
  danmaku_area: "full",
  download_dir: "",
};

const DEFAULT_ACCOUNT: AccountInfo = { logged_in: false, uname: "", mid: 0, face: "", level: 0 };

/** 整个 3D 舞台的总控：数据加载、3D 场景切换、播放状态、与 CPUI 宿主 / 独立壳的交互。 */
export class StageApp {
  readonly embed: boolean;
  private readonly engine: StageEngine;
  private readonly explore: ExploreScene;
  private readonly cinema: CinemaScene;
  private readonly danmaku: DanmakuController;
  private readonly exploreOv: ExploreOverlay;
  private readonly cinemaOv: CinemaOverlay;
  private readonly shell: StandaloneShell | null = null;
  private readonly stageRoot: HTMLElement;

  private ws: WsClient | null = null;
  private wsOpen = false;
  private wsLastSent = 0;

  private mode: "explore" | "cinema" = "explore";
  private panel: ShellPage | null = null;

  // 数据状态
  private category = "popular";
  private feedCache = new Map<string, FeedResponse>();
  private feedToken = 0;
  private favorites: VideoCard[] = [];
  private history: HistoryItem[] = [];
  private settings: PublicSettings = { ...DEFAULT_SETTINGS };
  private account: AccountInfo = { ...DEFAULT_ACCOUNT };
  private dataDir = "";
  private version = "1.6.1";

  // 合流播放
  private lastPlayInfo: PlayInfo | null = null;
  private currentQualityPref = "auto";
  private mergeDisabledForOpen = false;

  // 播放状态
  private currentCard: VideoCard | null = null;
  private currentResume = 0;
  private openToken = 0;
  private queue: VideoCard[] = [];
  private queueIndex = 0;
  private related: VideoCard[] = [];
  private lastPlayback: PlaybackState | null = null;
  private lastErrorNotified = "";
  private immersive = false;
  private fullscreen = false;

  // 下载状态
  private downloads: DownloadsResponse = { items: [], dir: "", ffmpeg: true, active: 0 };
  private dlBusy = false;
  private dlPollTimer: number | null = null;
  private dlAutoTimer: number | null = null;
  private downloadsLoaded = false;
  private eventWs: WsClient | null = null;

  // 独立版搜索
  private search = {
    keyword: "",
    page: 1,
    resp: null as SearchResponse | null,
    loading: false,
    error: "",
  };
  private searchToken = 0;

  // 循环与持久化
  private raf = 0;
  private uiAccum = 0;
  private wsAccum = 0;
  private progressAccum = 0;
  private lastProgressAt = 0;
  private volumeSaveTimer: number | null = null;
  private resizeObs: ResizeObserver | null = null;

  constructor() {
    const params = new URLSearchParams(location.search);
    this.embed = params.get("embed") === "1";
    document.documentElement.dataset.mode = this.embed ? "embed" : "standalone";

    const stageRoot = document.getElementById("stage-root");
    const glCanvas = document.getElementById("gl") as HTMLCanvasElement | null;
    const danmakuLayer = document.getElementById("danmaku-layer");
    const overlayHost = document.getElementById("overlay");
    const videoEl = document.getElementById("stage-video") as HTMLVideoElement | null;
    const panelRoot = document.getElementById("panel-root");
    const shellRoot = document.getElementById("shell");
    if (!stageRoot || !glCanvas || !danmakuLayer || !overlayHost || !videoEl || !panelRoot || !shellRoot) {
      throw new Error("BiliStage 页面缺少必要的 DOM 节点");
    }
    this.stageRoot = stageRoot;

    this.engine = new StageEngine(glCanvas, {
      onAutoQuality: (scale) => console.info("[BiliStage] 帧率偏低，已自动降低内部渲染分辨率：", scale.toFixed(2)),
    });

    this.exploreOv = new ExploreOverlay(overlayHost, {
      onOpen: () => this.openFromGallery(),
      onPrev: () => this.explore.prev(),
      onNext: () => this.explore.next(),
      onSelect: (i) => this.explore.select(i, true),
      onRefresh: () => void this.loadFeed(this.category, true),
      onRetry: () => void this.loadFeed(this.category, true),
    });

    this.cinemaOv = new CinemaOverlay(overlayHost, {
      onBack: () => this.backToExplore(true),
      onToggle: () => this.cinema.togglePlay(),
      onSeek: (f) => {
        const total = this.cinema.getDuration() || this.currentCard?.duration || 0;
        if (total > 0) this.cinema.seek(f * total);
      },
      onVolume: (v) => this.setUserVolume(v),
      onToggleMute: () => this.toggleMute(),
      onToggleCurve: () => this.toggleCurve(),
      onToggleDanmaku: () => this.toggleDanmaku(),
      onToggleGlow: () => this.toggleGlow(),
      onSelectQuality: (value) => void this.changeVideoQuality(value),
      onDanmakuSettings: (patch) => this.updateDanmakuSettings(patch),
      onStartDownload: (quality) => void this.startCurrentDownload(quality),
      onDownloadAction: (action, id) => void this.handleDownloadAction(action, id),
      onToggleFavorite: () => void this.toggleFavoriteCurrent(),
      onImmersive: () => this.toggleImmersive(),
      onToggleFullscreen: () => this.toggleFullscreen(),
      onRetry: () => this.retryCurrent(),
      onOpenBili: () => this.openCurrentInBili(),
    });

    this.explore = new ExploreScene(this.engine.renderer, {
      onFocusChange: (index, item) => {
        this.exploreOv.setFocus(index, item);
      },
      onOpen: () => this.openFromGallery(),
    });

    this.cinema = new CinemaScene(this.engine.renderer, videoEl, {
      onPlayback: (state) => this.onCinemaPlayback(state),
      onError: (message) => this.onCinemaError(message),
      onAutoplayBlocked: () => {
        if (this.embed) {
          this.sendHost({ type: "toast", message: "点击 3D 画面中央的播放按钮开始播放", tone: "info" });
        } else {
          this.showStageToast("点击画面中央的播放按钮开始播放");
        }
      },
    });

    this.danmaku = new DanmakuController(danmakuLayer);

    if (!this.embed) {
      this.shell = new StandaloneShell(shellRoot, panelRoot, {
        onNav: (page) => this.handleNav(page),
        onCategory: (id) => {
          this.closePanelInternal();
          this.showExplore(id, false);
        },
        onSearchSubmit: (keyword) => {
          if (!keyword) {
            this.search = { keyword: "", page: 1, resp: null, loading: false, error: "" };
            this.setPanel("search");
            this.shell?.renderSearch({ keyword: "", loading: false, error: "", page: 1, resp: null });
            this.updateShell();
            return;
          }
          void this.runSearch(keyword, 1);
        },
        onSearchPage: (page) => {
          if (this.search.keyword) void this.runSearch(this.search.keyword, page);
        },
        onRetrySearch: () => {
          if (this.search.keyword) void this.runSearch(this.search.keyword, this.search.page);
        },
        onQuickSearch: (keyword) => {
          this.shell?.setSearchInputValue(keyword);
          void this.runSearch(keyword, 1);
        },
        onRefresh: () => this.handleRefresh(),
        onImmersive: () => this.toggleImmersive(),
        onPlayToggle: () => this.handleShellPlayToggle(),
        onPrev: () => this.handleShellPrev(),
        onNext: () => this.handleShellNext(),
        onSeekFraction: (f) => this.handleShellSeek(f),
        onFavoriteToggle: () => void this.toggleFavoriteCurrent(),
        onOpenBili: () => this.openCurrentInBili(),
        onPlayCard: (card, origin, resume) => this.handlePlayCardFromPanel(card, origin, resume),
        onRemoveFavorite: (card) => void this.removeFavorite(card),
        onClearFavorites: () => void this.clearFavorites(),
        onRemoveHistory: (bvid) => void this.removeHistory(bvid),
        onClearHistory: () => void this.clearHistory(),
        onSaveSessdata: (value) => void this.saveSessdata(value),
        onClearSessdata: () => void this.saveSessdata(""),
        onSettingsPatch: (patch) => void this.patchSettings(patch),
        onDownloadAction: (action, id) => void this.handleDownloadAction(action, id),
        onRefreshDownloads: () => void this.refreshDownloads(true),
        onClosePanel: () => this.closePanelInternal(),
        onGoExplore: () => {
          this.closePanelInternal();
          this.showExplore(this.category, false);
        },
      });
    }
  }

  // ------------------------------------------------------------------
  // 启动
  // ------------------------------------------------------------------

  async start() {
    // 先拉取完整分区树（21 主分区 + 128 二级分区），再渲染侧栏与首屏分类标题
    await this.loadCategories();
    this.exploreOv.setVisible(true);
    this.cinemaOv.setVisible(false);
    this.exploreOv.setCategory(this.category);
    this.exploreOv.setLoading(true);
    this.cinemaOv.setCurve(true);
    this.cinemaOv.setDanmaku(true);

    this.engine.resize();
    this.engine.setActive(this.explore);
    this.engine.start();
    this.startUiLoop();

    window.addEventListener("resize", () => this.engine.resize());
    window.addEventListener("keydown", this.onKeyDown);
    document.addEventListener("fullscreenchange", this.onFullscreenChange);
    document.addEventListener("webkitfullscreenchange", this.onFullscreenChange as EventListener);
    if (typeof ResizeObserver !== "undefined") {
      this.resizeObs = new ResizeObserver(() => this.engine.resize());
      this.resizeObs.observe(this.stageRoot);
    }

    this.updateShell();
    void this.bootstrapState();
    void this.refreshDownloads(false);
    void this.loadFeed(this.category, false);
    if (this.embed) this.connectHost();
    else this.connectStandaloneEvents();
  }

  private async loadCategories() {
    try {
      const resp = await api.categories();
      setCategoryGroups(resp.groups);
      this.shell?.setCategories();
    } catch (err) {
      console.warn("[BiliStage] 读取全量分区列表失败，使用内置兜底分区", err);
    }
  }

  private async bootstrapState() {
    try {
      const snap = await api.state();
      this.applySnapshot(snap);
    } catch (err) {
      console.warn("[BiliStage] 读取本地状态失败，使用默认设置", err);
      this.applyPublicSettings(this.settings);
    }
    this.updateShell();
  }

  private connectHost() {
    const ws = new WsClient(wsUrl());
    this.ws = ws;
    ws.onStatus = (status) => {
      this.wsOpen = status === "open";
      if (status === "open") {
        this.wsLastSent = 0;
        ws.send({ type: "stage_ready" });
      }
    };
    ws.onMessage = (msg) => this.handleHostMessage(msg);
    ws.connect();
  }

  /** 独立网页版也接上本地后端的 WS 广播，用于实时接收下载任务进度。 */
  private connectStandaloneEvents() {
    const ws = new WsClient(wsUrl());
    this.eventWs = ws;
    ws.onMessage = (msg) => {
      if (msg && msg.type === "downloads") this.applyDownloads(msg as DownloadsResponse);
    };
    ws.connect();
  }

  // ------------------------------------------------------------------
  // 宿主（CPUI）消息
  // ------------------------------------------------------------------

  private sendHost(payload: Record<string, unknown>) {
    if (!this.embed || !this.ws) return;
    this.ws.send(payload);
  }

  private handleHostMessage(msg: any) {
    if (!msg || typeof msg !== "object") return;
    switch (msg.type) {
      case "settings": {
        const s = msg.settings || {};
        const prevQuality = normalizeQualityPref(this.settings.video_quality);
        const next: PublicSettings = {
          ...this.settings,
          ...(typeof s.stage_quality === "string" ? { stage_quality: s.stage_quality } : {}),
          ...(typeof s.stage_glow === "boolean" ? { stage_glow: s.stage_glow } : {}),
          ...(typeof s.auto_rotate === "boolean" ? { auto_rotate: s.auto_rotate } : {}),
          ...(typeof s.danmaku === "boolean" ? { danmaku: s.danmaku } : {}),
          ...(typeof s.video_quality === "string" ? { video_quality: normalizeQualityPref(s.video_quality) } : {}),
          ...(typeof s.danmaku_opacity === "number" ? { danmaku_opacity: s.danmaku_opacity } : {}),
          ...(typeof s.danmaku_scale === "number" ? { danmaku_scale: s.danmaku_scale } : {}),
          ...(typeof s.danmaku_speed === "number" ? { danmaku_speed: s.danmaku_speed } : {}),
          ...(typeof s.danmaku_density === "string" ? { danmaku_density: s.danmaku_density } : {}),
          ...(typeof s.danmaku_area === "string" ? { danmaku_area: s.danmaku_area } : {}),
          ...(typeof s.download_dir === "string" ? { download_dir: s.download_dir } : {}),
        };
        this.applyPublicSettings(next);
        // 宿主（CPUI 原生设置页）改了视频清晰度：正在放映厅时按新清晰度重载当前视频
        if (normalizeQualityPref(next.video_quality) !== prevQuality && this.mode === "cinema" && this.currentCard) {
          this.reloadForQuality(normalizeQualityPref(next.video_quality), true);
        }
        break;
      }
      case "route": {
        if (msg.route === "explore") {
          this.showExplore(typeof msg.category === "string" ? msg.category : this.category, true);
        }
        break;
      }
      case "open_video": {
        const video = msg.video as VideoCard | undefined;
        if (video && typeof video.bvid === "string" && video.bvid) {
          const resume = Number(msg.resume) || 0;
          this.queue = [video];
          this.queueIndex = 0;
          void this.enterCinema(video, resume, {
            autoplay: msg.autoplay !== false,
            fromHost: true,
            sendRoute: false,
          });
        }
        break;
      }
      case "command":
        this.handleHostCommand(msg);
        break;
      case "layout":
        this.setImmersive(!!msg.immersive, true);
        break;
      case "downloads":
        this.applyDownloads(msg as DownloadsResponse);
        break;
      case "fullscreen":
        this.applyFullscreen(!!msg.on, true);
        break;
      default:
        break;
    }
  }

  private handleHostCommand(msg: any) {
    const action = String(msg.action || "");
    if (action === "toggle_play") {
      if (this.mode === "cinema") {
        this.cinema.togglePlay();
      } else if (this.currentCard) {
        const resume = this.lastPlayback?.time ?? this.currentResume ?? 0;
        void this.enterCinema(this.currentCard, resume, { autoplay: true, fromHost: false, sendRoute: true });
      }
    } else if (action === "pause") {
      this.cinema.pause();
    } else if (action === "seek") {
      const value = Math.max(0, Number(msg.value) || 0);
      if (this.mode === "cinema") {
        this.cinema.seek(value);
      } else if (this.currentCard) {
        void this.enterCinema(this.currentCard, value, { autoplay: false, fromHost: false, sendRoute: true });
      }
    } else if (action === "set_favorite") {
      const value = !!msg.value;
      const card = this.cinema.getInfo()?.video ?? this.currentCard;
      if (card) this.setLocalFavorite(card, value);
    } else if (action === "toggle_fullscreen") {
      this.toggleFullscreen();
    }
  }

  // ------------------------------------------------------------------
  // 设置与本地状态
  // ------------------------------------------------------------------

  private applySnapshot(snap: StateSnapshot) {
    this.favorites = Array.isArray(snap.favorites) ? snap.favorites : [];
    this.history = Array.isArray(snap.history) ? snap.history : [];
    this.account = snap.account || { ...DEFAULT_ACCOUNT };
    this.dataDir = snap.data_dir || this.dataDir;
    this.version = snap.version || this.version;
    this.applyPublicSettings({ ...DEFAULT_SETTINGS, ...(snap.settings || {}) });
    if (this.shell) {
      if (this.panel === "favorites") this.shell.renderFavorites(this.favorites);
      else if (this.panel === "history") this.shell.renderHistory(this.history);
      else if (this.panel === "downloads") this.shell.renderDownloads(this.downloadsPayload());
      else if (this.panel === "settings") this.shell.renderSettings(this.settingsPayload());
    }
    this.refreshFavoriteUi();
    this.updateShell();
  }

  private danmakuConfig(): DanmakuSettings {
    return normalizeDanmakuSettings({
      opacity: this.settings.danmaku_opacity,
      scale: this.settings.danmaku_scale,
      speed: this.settings.danmaku_speed,
      density: this.settings.danmaku_density as DanmakuSettings["density"],
      area: this.settings.danmaku_area as DanmakuSettings["area"],
    });
  }

  private applyPublicSettings(pub: PublicSettings) {
    this.settings = { ...this.settings, ...pub };
    this.engine.setGlow(this.settings.stage_glow !== false);
    this.engine.setQuality(normalizeQuality(this.settings.stage_quality));
    this.cinemaOv.setGlow(this.settings.stage_glow !== false);
    this.explore.setAutoRotate(this.settings.auto_rotate);
    this.danmaku.setEnabled(this.settings.danmaku);
    const dm = this.danmakuConfig();
    this.danmaku.configure(dm);
    this.cinemaOv.setDanmaku(this.settings.danmaku);
    this.cinemaOv.setDanmakuSettings(dm);
    this.cinema.setVolume(this.settings.volume, false);
    this.refreshFavoriteUi();
  }

  private settingsPayload() {
    return { settings: this.settings, account: this.account, dataDir: this.dataDir, version: this.version };
  }

  private async patchSettings(patch: SettingsPatch) {
    // 先本地生效，界面立即响应
    const local: PublicSettings = { ...this.settings };
    if (patch.stage_quality !== undefined) local.stage_quality = patch.stage_quality;
    if (patch.stage_glow !== undefined) local.stage_glow = patch.stage_glow;
    if (patch.auto_rotate !== undefined) local.auto_rotate = patch.auto_rotate;
    if (patch.danmaku !== undefined) local.danmaku = patch.danmaku;
    if (patch.volume !== undefined) local.volume = patch.volume;
    if (patch.video_quality !== undefined) local.video_quality = normalizeQualityPref(patch.video_quality);
    if (patch.download_dir !== undefined) local.download_dir = patch.download_dir;
    const dmPatch: Partial<DanmakuSettings> = {};
    if (patch.danmaku_opacity !== undefined) dmPatch.opacity = patch.danmaku_opacity;
    if (patch.danmaku_scale !== undefined) dmPatch.scale = patch.danmaku_scale;
    if (patch.danmaku_speed !== undefined) dmPatch.speed = patch.danmaku_speed;
    if (patch.danmaku_density !== undefined) dmPatch.density = patch.danmaku_density as DanmakuSettings["density"];
    if (patch.danmaku_area !== undefined) dmPatch.area = patch.danmaku_area as DanmakuSettings["area"];
    if (Object.keys(dmPatch).length > 0) {
      const dm = normalizeDanmakuSettings({ ...this.danmakuConfig(), ...dmPatch });
      local.danmaku_opacity = dm.opacity;
      local.danmaku_scale = dm.scale;
      local.danmaku_speed = dm.speed;
      local.danmaku_density = dm.density;
      local.danmaku_area = dm.area;
    }
    this.applyPublicSettings(local);
    try {
      const snap = await api.patchSettings(patch);
      this.applySnapshot(snap);
    } catch (err) {
      const msg = err instanceof Error ? err.message : "网络错误";
      if (this.embed) this.sendHost({ type: "toast", message: `设置保存失败：${msg}`, tone: "error" });
      else this.showStageToast(`设置保存失败：${msg}`, true);
    }
  }

  private async saveSessdata(value: string) {
    const trimmed = value.trim();
    try {
      const snap = await api.patchSettings({ sessdata: trimmed });
      this.applySnapshot(snap);
      if (this.embed) {
        this.sendHost({
          type: "toast",
          message: trimmed ? "登录态已保存，正在使用账号请求视频流" : "已清除 SESSDATA，恢复匿名访问",
          tone: trimmed ? "success" : "info",
        });
      } else {
        this.showStageToast(trimmed ? "登录态已保存，正在校验账号…" : "已清除 SESSDATA，恢复匿名访问");
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : "网络错误";
      this.showStageToast(`保存失败：${msg}`, true);
    }
  }

  private isFavorite(bvid: string): boolean {
    return this.favorites.some((v) => v.bvid === bvid);
  }

  private setLocalFavorite(card: VideoCard, favorited: boolean) {
    if (favorited) {
      this.favorites = [card, ...this.favorites.filter((v) => v.bvid !== card.bvid)];
    } else {
      this.favorites = this.favorites.filter((v) => v.bvid !== card.bvid);
    }
    this.refreshFavoriteUi();
    this.updateShell();
  }

  private refreshFavoriteUi() {
    const bvid = this.cinema.getInfo()?.video.bvid ?? this.currentCard?.bvid ?? "";
    if (bvid) this.cinemaOv.setFavorite(this.isFavorite(bvid));
  }

  private async toggleFavoriteCurrent() {
    const card = this.cinema.getInfo()?.video ?? this.currentCard;
    if (!card) return;
    const favorited = !this.isFavorite(card.bvid);
    this.setLocalFavorite(card, favorited);
    if (!this.embed) {
      this.showStageToast(favorited ? "已收藏到本地收藏夹" : "已取消收藏");
    } else {
      this.sendHost({ type: "favorite_changed", bvid: card.bvid, favorited, video: card });
    }
    try {
      const snap = await api.setFavorite(card, favorited);
      this.applySnapshot(snap);
    } catch (err) {
      const msg = err instanceof Error ? err.message : "网络错误";
      if (this.embed) this.sendHost({ type: "toast", message: `收藏保存失败：${msg}`, tone: "error" });
      else this.showStageToast(`收藏保存失败：${msg}`, true);
    }
  }

  // ------------------------------------------------------------------
  // 发现 3D
  // ------------------------------------------------------------------

  private applyFeed(feed: FeedResponse) {
    this.exploreOv.setCategory(feed.category);
    this.exploreOv.setLoading(false);
    if (feed.items.length === 0) {
      this.explore.setItems([]);
      this.exploreOv.setItems([], 0);
      this.exploreOv.setEmpty(feed.note || "该分区暂时没有可展示的视频，换一个分区试试");
      this.queue = [];
      this.queueIndex = 0;
      this.updateShell();
      return;
    }
    this.explore.setItems(feed.items);
    this.exploreOv.setItems(feed.items, 0);
    this.queue = feed.items.slice();
    this.queueIndex = 0;
    this.updateShell();
  }

  private async loadFeed(category: string, force: boolean) {
    const token = ++this.feedToken;
    const hasItems = this.category === category && this.explore.getItems().length > 0;
    if (!hasItems && !this.feedCache.has(category)) this.exploreOv.setLoading(true);
    try {
      const feed = await api.feed(category, force);
      if (token !== this.feedToken) return;
      const old = this.feedCache.get(category);
      const changed =
        !old ||
        old.fetched_at !== feed.fetched_at ||
        old.items.length !== feed.items.length ||
        old.items.some((v, i) => v.bvid !== feed.items[i]?.bvid);
      this.feedCache.set(category, feed);
      if (this.category !== category) return;
      if (changed || this.explore.getItems().length === 0) {
        this.applyFeed(feed);
      } else if (this.mode === "explore") {
        this.exploreOv.setLoading(false);
      }
    } catch (err) {
      if (token !== this.feedToken) return;
      if (this.category !== category) return;
      const msg = err instanceof Error ? err.message : "加载失败";
      if (this.explore.getItems().length === 0) {
        this.exploreOv.setError(msg);
      } else {
        this.exploreOv.setLoading(false);
        if (this.embed) this.sendHost({ type: "toast", message: `刷新星轨失败，沿用缓存：${msg}`, tone: "error" });
        else this.showStageToast(`刷新失败：${msg}`, true);
      }
    }
  }

  private showExplore(category: string, fromHost: boolean) {
    const cat = isKnownCategory(category) ? category : this.category;
    const changedCat = cat !== this.category;
    this.category = cat;
    this.closePanelInternal();
    this.openToken += 1;

    if (this.mode === "cinema") {
      const prev = this.lastPlayback;
      if (prev && prev.bvid) {
        const snap: PlaybackState = {
          ...prev,
          playing: false,
          time: this.cinema.getTime(),
          duration: this.cinema.getDuration() || prev.duration,
        };
        this.lastPlayback = snap;
        void this.reportProgress(snap);
        if (fromHost) this.sendPlayback(snap, true);
      }
      this.cinema.pause();
      this.mode = "explore";
      this.cinemaOv.setVisible(false);
      this.danmaku.clear();
      this.danmaku.setPlaying(false);
      this.engine.setActive(this.explore);
    }

    this.exploreOv.setVisible(true);
    this.exploreOv.setCategory(cat);
    const cached = this.feedCache.get(cat);
    if (cached && cached.items.length > 0) {
      if (changedCat || this.explore.getItems().length === 0) {
        this.applyFeed(cached);
      } else if (this.mode === "explore") {
        this.exploreOv.setLoading(false);
      }
    } else if (changedCat || this.explore.getItems().length === 0) {
      this.explore.setItems([]);
      this.exploreOv.setLoading(true);
    }
    this.updateShell();
    void this.loadFeed(cat, false);
  }

  private openFromGallery() {
    const item = this.explore.getSelectedItem();
    if (!item) return;
    const items = this.explore.getItems();
    this.queue = items.slice();
    this.queueIndex = Math.max(0, this.explore.getSelectedIndex());
    void this.enterCinema(item, 0, { autoplay: true, fromHost: false, sendRoute: true });
  }

  // ------------------------------------------------------------------
  // 3D 放映厅
  // ------------------------------------------------------------------

  private async enterCinema(
    card: VideoCard,
    resume: number,
    opts: { autoplay?: boolean; fromHost?: boolean; sendRoute?: boolean; quality?: string; merge?: boolean },
  ) {
    const autoplay = opts.autoplay !== false;
    const quality = normalizeQualityPref(opts.quality ?? this.settings.video_quality);
    const allowMerge = opts.merge !== false;
    this.closePanelInternal();
    this.openToken += 1;
    const token = this.openToken;
    this.currentCard = card;
    this.currentResume = Math.max(0, resume || 0);
    this.currentQualityPref = quality;
    this.mergeDisabledForOpen = !allowMerge;
    this.lastPlayInfo = null;
    this.related = [];
    this.lastErrorNotified = "";
    this.lastProgressAt = 0;
    this.progressAccum = 0;
    this.wsAccum = 0;
    this.lastPlayback = {
      bvid: card.bvid,
      video: card,
      playing: false,
      time: this.currentResume,
      duration: card.duration || 0,
      quality: "正在解析视频流…",
      error: "",
      ended: false,
    };

    if (!opts.fromHost && opts.sendRoute) {
      this.sendHost({
        type: "stage_route",
        route: "watch",
        video: card,
        resume: this.currentResume,
        category: this.category,
      });
    }

    if (this.mode !== "cinema") {
      this.mode = "cinema";
      this.engine.setActive(this.cinema);
    }
    this.exploreOv.setVisible(false);
    this.cinemaOv.setVisible(true);
    this.cinemaOv.setVideo(card, this.isFavorite(card.bvid));
    this.cinemaOv.setQuality("解析中…");
    this.cinemaOv.setQualityOptions([], quality);
    this.cinemaOv.setDownloadData({
      bvid: card.bvid,
      qualities: [],
      jobs: this.downloads.items,
      dir: this.downloads.dir,
      ffmpeg: this.downloads.ffmpeg,
      busy: this.dlBusy,
    });
    this.cinemaOv.setVolumeState(this.settings.volume, this.cinema.isMuted());
    this.cinema.clearMedia();
    this.cinema.setPoster(card.pic);
    this.cinema.setVolume(this.settings.volume, false);
    this.danmaku.useFallback();
    this.danmaku.setComments([]);
    this.danmaku.setPlaying(false);
    this.updateShell();

    try {
      const detail = await api.video(card.bvid);
      if (token !== this.openToken) return;
      const merged = mergeCard(card, detail.video, detail.cid);
      this.currentCard = merged;
      if (this.lastPlayback && this.lastPlayback.bvid === merged.bvid) {
        this.lastPlayback = { ...this.lastPlayback, video: merged, duration: this.lastPlayback.duration || merged.duration };
      }
      let playInfo: PlayInfo;
      try {
        const fetched = await this.fetchPlayableInfo(
          token,
          card.bvid,
          detail.cid || merged.cid || undefined,
          quality,
          allowMerge,
        );
        if (token !== this.openToken || !fetched) return;
        playInfo = fetched;
      } catch (err) {
        if (token !== this.openToken) return;
        if (allowMerge) {
          // 合流解析或合流任务失败：自动回退到旧单文件链路重试一次，不影响继续观看
          const reason = err instanceof Error ? err.message : "合流不可用";
          this.showStageToast(`合流播放不可用（${truncate(reason, 32)}），已回退到单文件清晰度`, true);
          // 回退时用 auto 让旧链路挑当前账号可得的最好单文件档位（不修改用户保存的清晰度偏好）
          void this.enterCinema(card, this.currentResume, {
            autoplay,
            fromHost: true,
            sendRoute: false,
            quality: "auto",
            merge: false,
          });
          return;
        }
        throw err;
      }
      this.lastPlayInfo = playInfo;
      const livePlayable = !!(playInfo.live && isLiveMseSupported(playInfo.live.mime));
      // PlayInfo.hdr/dolby_vision 是「整部稿件是否提供 HDR/杜比视界档位」的聚合标记，当前档位徽标要按实际 qn 取
      const currentQuality = Array.isArray(playInfo.qualities)
        ? playInfo.qualities.find((q) => q.qn === playInfo.quality)
        : undefined;
      const actualBadges: string[] = [];
      if (currentQuality ? currentQuality.hdr : playInfo.hdr) actualBadges.push("HDR");
      if (currentQuality ? currentQuality.dolby_vision : playInfo.dolby_vision) actualBadges.push("杜比视界");
      if (livePlayable) actualBadges.push("实时混流");
      else if (playInfo.merged) actualBadges.push("合流");
      this.cinemaOv.setQuality(playInfo.quality_label || "高清 720P", actualBadges);
      this.cinemaOv.setQualityOptions(this.buildQualityMenu(playInfo), quality);
      this.cinemaOv.setDownloadData({
        bvid: card.bvid,
        qualities: this.buildDownloadQualities(playInfo),
        jobs: this.downloads.items,
        dir: this.downloads.dir,
        ffmpeg: this.downloads.ffmpeg,
        busy: this.dlBusy,
      });
      this.cinemaOv.setLoading(
        true,
        livePlayable ? "正在实时混流…" : playInfo.merged ? "正在接入合流视频流…" : "正在接入视频流…",
        livePlayable
          ? "DASH 音视频边下边混 · 正在预热曲面巨幕"
          : playInfo.merged
            ? "本地合流成片已就绪 · 正在预热曲面巨幕"
            : "视频流经本地代理转发 · 正在预热曲面巨幕",
      );

      api
        .comments({ aid: merged.aid || undefined, bvid: card.bvid })
        .then((res) => {
          if (token === this.openToken) this.danmaku.setComments(res.items);
        })
        .catch(() => undefined);
      api
        .related(card.bvid)
        .then((res) => {
          if (token === this.openToken) this.related = res.items;
        })
        .catch(() => undefined);

      this.cinema.load({
        video: merged,
        playInfo,
        detail,
        resume: this.currentResume,
        autoplay,
      });
    } catch (err) {
      if (token !== this.openToken) return;
      this.handleOpenFailure(card.bvid, err instanceof Error ? err.message : "加载视频信息失败");
    }
  }

  /**
   * 解析播放地址；若选中的高清档位需要后台 DASH 合流：
   * - 浏览器 MSE 支持该编码时，直接返回带 `live` 的 PlayInfo，由放映厅边下边混秒开；
   * - 不支持时显示缓存进度并轮询 `/api/merge/<id>`，合流完成后重新请求拿到 `/api/merged/<id>.mp4`。
   */
  private async fetchPlayableInfo(
    token: number,
    bvid: string,
    cid: number | undefined,
    quality: string,
    allowMerge: boolean,
  ): Promise<PlayInfo | null> {
    for (let attempt = 0; attempt < 8; attempt++) {
      if (token !== this.openToken) return null;
      const info = await api.play(bvid, cid, quality, allowMerge);
      if (token !== this.openToken) return null;
      // 实时混流可用时直接进入 MSE 边下边播，不再等待完整缓存
      const liveReady = !!(info.live && isLiveMseSupported(info.live.mime));
      const pending = allowMerge && !!info.merge && info.merge.status !== "done" && !liveReady;
      if (!pending) return info;
      const label = info.quality_label || "所选清晰度";
      const targetQuality = Array.isArray(info.qualities)
        ? info.qualities.find((q) => q.qn === (info.merge?.quality ?? info.quality))
        : undefined;
      const badges: string[] = [];
      if (targetQuality ? targetQuality.hdr : info.hdr) badges.push("HDR");
      if (targetQuality ? targetQuality.dolby_vision : info.dolby_vision) badges.push("杜比视界");
      badges.push("合流");
      this.cinemaOv.setQuality(label, badges);
      if (this.lastPlayback) {
        this.lastPlayback = { ...this.lastPlayback, quality: `${label} · 合流中` };
      }
      const initial = info.merge!;
      this.applyMergeProgress(initial, label);
      const final = await this.waitForMerge(token, initial, label);
      if (token !== this.openToken || !final) return null;
      if (final.status === "error") {
        throw new Error(final.error || "合流任务失败");
      }
      // 合流完成：下轮循环重新请求 /api/play?merge=1，后端直接命中本地成片返回可播地址
    }
    throw new Error("合流任务未能在预期时间内完成");
  }

  /** 轮询后台合流进度（600ms 一次），实时更新加载进度条，直到完成 / 失败 / 页面已切走。 */
  private async waitForMerge(token: number, initial: MergeProgress, label: string): Promise<MergeProgress | null> {
    let prog = initial;
    let failures = 0;
    while (prog.status !== "done" && prog.status !== "error") {
      await new Promise<void>((resolve) => window.setTimeout(resolve, 600));
      if (token !== this.openToken) return null;
      try {
        prog = await api.mergeStatus(prog.id);
        failures = 0;
      } catch (err) {
        failures += 1;
        if (failures >= 5) {
          return { ...prog, status: "error", error: err instanceof Error ? err.message : "查询合流进度失败" };
        }
        continue;
      }
      if (token !== this.openToken) return null;
      if (prog.status !== "done" && prog.status !== "error") this.applyMergeProgress(prog, label);
    }
    return prog;
  }

  /** 把后台合流进度映射到加载遮罩：标题 + 阶段/百分比/已下载体积/速度 + 细进度条。 */
  private applyMergeProgress(prog: MergeProgress, label: string) {
    const title = `正在合流 ${label}`;
    if (prog.status === "error") {
      this.cinemaOv.setLoading(true, title, `合流失败：${truncate(prog.error || "未知错误", 48)}`, null);
      return;
    }
    if (prog.status === "preparing") {
      this.cinemaOv.setLoading(true, title, "正在准备实时混流任务 · 首次播放后自动缓存", 0.02);
      return;
    }
    if (prog.status === "merging") {
      this.cinemaOv.setLoading(true, title, "正在封装本地缓存成片 · 即将接入 3D 曲面巨幕", 0.96);
      return;
    }
    const pct = Math.max(0, Math.min(100, Math.round((prog.progress || 0) * 100)));
    const parts: string[] = [`${prog.phase || "下载中"} ${pct}%`];
    if (prog.total > 0) parts.push(`${formatBytes(prog.downloaded)} / ${formatBytes(prog.total)}`);
    else if (prog.downloaded > 0) parts.push(formatBytes(prog.downloaded));
    const speed = formatSpeed(prog.speed || 0);
    if (speed) parts.push(speed);
    parts.push("首次合流后自动缓存");
    this.cinemaOv.setLoading(true, title, parts.join(" · "), Math.max(0.02, prog.progress || 0));
  }

  /** 由后端探测的完整清晰度目录生成清晰度菜单（含 HDR / 杜比视界 / 4K / 60帧 / 8K 徽标与权限提示）。 */
  private buildQualityMenu(playInfo: PlayInfo): QualityMenuItem[] {
    const items: QualityMenuItem[] = [{ value: "auto", label: "自动（最高可得）" }];
    const actualSlug = qualitySlugForQn(playInfo.quality);
    const qualities = Array.isArray(playInfo.qualities) ? playInfo.qualities : [];
    if (qualities.length > 0) {
      const curQn = playInfo.quality;
      // ffmpeg 就绪且该档 DASH 音视频齐备时，即使当前 PlayInfo 是回退链路（merge=0）下发的，
      // 点击档位也会以 merge=1 重新解析实时混流，不能在菜单里禁用或误标「需 ffmpeg」
      const ffmpegReady = !!this.downloads.ffmpeg;
      for (const q of qualities) {
        const tags = [...(q.tags || [])];
        let note = q.note || "";
        const ffmpegKnownMissing = note.includes("ffmpeg");
        const canLiveMerge = ffmpegReady && !ffmpegKnownMissing && !!q.merge_playable && !!q.needs_merge;
        const playable = !!q.playable || canLiveMerge;
        if (canLiveMerge) {
          if (!tags.some((t) => t.includes("混流") || t.includes("合流"))) tags.push("实时混流");
          note = "实时混流播放（边下边混，首次自动缓存）";
        } else if (!playable) {
          if (q.downloadable && q.needs_merge) {
            note = ffmpegKnownMissing ? note : "仅下载可用（需 ffmpeg 合流播放）";
          } else if (!note) {
            note = "当前不可播放";
          }
        } else if (note.includes("合流") && !note.includes("ffmpeg")) {
          note = "";
        }
        items.push({
          value: qualityPrefForQn(q.qn),
          label: q.label,
          tags,
          note: note || undefined,
          disabled: !playable,
          current: q.qn === curQn || q.short === actualSlug,
        });
      }
      if (actualSlug && !items.some((it) => it.value === actualSlug || it.current)) {
        items.push({ value: actualSlug, label: `${actualSlug}P`, current: true });
      }
      return items;
    }
    // 兜底：旧后端未返回 qualities 时仍按 accept 列表展示基础档位
    const accept = Array.isArray(playInfo.accept_quality) ? playInfo.accept_quality : [];
    const desc = Array.isArray(playInfo.accept_description) ? playInfo.accept_description : [];
    const seen = new Set<string>(["auto"]);
    const supported = new Set([80, 64, 32, 16]);
    for (let i = 0; i < accept.length; i++) {
      const qn = accept[i];
      if (!supported.has(qn)) continue;
      const slug = qualitySlugForQn(qn);
      if (!slug || seen.has(slug)) continue;
      seen.add(slug);
      const text = (desc[i] || "").trim() || `${slug}P`;
      items.push({ value: slug, label: text, current: slug === actualSlug });
    }
    if (items.length === 1) {
      for (const [slug, label] of [
        ["1080", "高清 1080P"],
        ["720", "高清 720P"],
        ["480", "清晰 480P"],
        ["360", "流畅 360P"],
      ] as const) {
        items.push({ value: slug, label, current: slug === actualSlug });
      }
    } else if (actualSlug && !seen.has(actualSlug)) {
      items.push({ value: actualSlug, label: `${actualSlug}P`, current: true });
    }
    return items;
  }

  /** 由完整清晰度目录生成下载面板的清晰度选项（auto + 每档是否可下 / 需合流 / 需登录提示）。 */
  private buildDownloadQualities(playInfo: PlayInfo): DownloadQualityItem[] {
    const out: DownloadQualityItem[] = [
      { value: "auto", label: "自动（最高可下载档）", tags: ["自动"], note: "按当前账号权限自动选择单文件或 DASH 合流" },
    ];
    const qualities = Array.isArray(playInfo.qualities) ? playInfo.qualities : [];
    if (qualities.length > 0) {
      for (const q of qualities) {
        const tags = [...(q.tags || [])];
        let note = "";
        let disabled = false;
        if (q.downloadable) {
          note = q.needs_merge ? (this.downloads.ffmpeg ? "DASH 音视频合流" : "DASH（无 ffmpeg 时自动改用单文件）") : "单文件 MP4 直下";
          if (q.needs_merge && !tags.includes("DASH")) tags.push("DASH");
        } else {
          disabled = true;
          note = q.note || (q.playable ? "需登录 / 大会员" : "当前账号不可下载");
        }
        out.push({ value: qualityPrefForQn(q.qn), label: q.label, tags, note, disabled });
      }
      return out;
    }
    const accept = Array.isArray(playInfo.accept_quality) ? playInfo.accept_quality : [];
    const desc = Array.isArray(playInfo.accept_description) ? playInfo.accept_description : [];
    for (let i = 0; i < accept.length; i++) {
      const qn = accept[i];
      out.push({ value: qualityPrefForQn(qn), label: (desc[i] || "").trim() || `${qualityShortForQn(qn)}P`, tags: [] });
    }
    return out;
  }

  /** 在放映厅内按新清晰度重载当前视频（保留播放进度与播放状态）。 */
  private reloadForQuality(quality: string, fromHost: boolean) {
    const card = this.currentCard;
    if (!card || this.mode !== "cinema") return;
    const wasPlaying = !!(this.lastPlayback?.playing && !this.lastPlayback?.ended && !this.lastPlayback?.error);
    const time = this.cinema.getTime() || this.lastPlayback?.time || 0;
    this.lastErrorNotified = "";
    void this.enterCinema(card, time, { autoplay: wasPlaying, fromHost, sendRoute: false, quality });
  }

  /** 切换视频清晰度：保存偏好并立即按新清晰度重新解析播放地址。 */
  private async changeVideoQuality(raw: string) {
    const quality = normalizeQualityPref(raw);
    const saved = normalizeQualityPref(this.settings.video_quality);
    // 仅在「保存的偏好」和「当前实际生效偏好」都是这一档时才跳过；
    // 实时混流失败回退到 auto 时保存的偏好仍是原高档位，再次点击该档必须重新尝试
    if (quality === saved && quality === normalizeQualityPref(this.currentQualityPref)) return;
    this.settings = { ...this.settings, video_quality: quality };
    this.applyPublicSettings(this.settings);
    if (!this.embed) {
      const label =
        quality === "auto"
          ? "自动（最高可得）"
          : /^qn\d+$/.test(quality)
            ? qualityShortForQn(Number(quality.slice(2)))
            : `${quality}P`;
      this.showStageToast(`视频清晰度已切换为 ${label}`);
    }
    void api
      .patchSettings({ video_quality: quality })
      .then(() => {
        if (this.shell && this.panel === "settings") this.shell.renderSettings(this.settingsPayload());
      })
      .catch(() => undefined);
    this.reloadForQuality(quality, false);
  }

  /** 更新弹幕外观/节奏设置（不透明度、字号、速度、密度、显示区域），即时生效并持久化。 */
  private updateDanmakuSettings(patch: Partial<DanmakuSettings>) {
    const cfg = normalizeDanmakuSettings({ ...this.danmakuConfig(), ...patch });
    this.settings = {
      ...this.settings,
      danmaku_opacity: cfg.opacity,
      danmaku_scale: cfg.scale,
      danmaku_speed: cfg.speed,
      danmaku_density: cfg.density,
      danmaku_area: cfg.area,
    };
    this.danmaku.configure(cfg);
    this.cinemaOv.setDanmakuSettings(cfg);
    if (this.shell && this.panel === "settings") this.shell.renderSettings(this.settingsPayload());
    void api
      .patchSettings({
        danmaku_opacity: cfg.opacity,
        danmaku_scale: cfg.scale,
        danmaku_speed: cfg.speed,
        danmaku_density: cfg.density,
        danmaku_area: cfg.area,
      })
      .catch(() => undefined);
  }

  private handleOpenFailure(bvid: string, message: string) {
    const card = this.currentCard;
    const state: PlaybackState = {
      bvid,
      video: card ?? undefined,
      playing: false,
      time: this.currentResume,
      duration: card?.duration ?? 0,
      quality: "播放受限",
      error: message,
      ended: false,
    };
    this.lastPlayback = state;
    this.cinema.showExternalError(message);
    this.notifyPlaybackError(state);
    this.cinemaOv.setError(message);
    this.sendPlayback(state, true);
    this.updateShell();
  }

  private notifyPlaybackError(state: PlaybackState) {
    const err = (state.error || "").trim();
    if (!err) return;
    const key = `${state.bvid}|${err}`;
    if (this.lastErrorNotified === key) return;
    this.lastErrorNotified = key;
    this.cinemaOv.setError(err);
    if (this.embed) {
      this.sendHost({ type: "open_video_failed", bvid: state.bvid, error: err });
    } else {
      this.showStageToast(`播放失败：${err}`, true);
    }
  }

  private onCinemaPlayback(state: PlaybackState) {
    if (this.currentCard && state.bvid && state.bvid !== this.currentCard.bvid) return;
    const merged: PlaybackState = {
      ...state,
      video: state.video ?? this.currentCard ?? undefined,
    };
    this.lastPlayback = merged;
    if (merged.error) this.notifyPlaybackError(merged);
    const buffering = this.cinema.isBuffering();
    const loading = this.cinema.isLoading();
    this.cinemaOv.setState(merged, buffering, loading);
    if (this.mode === "cinema") {
      this.danmaku.setPlaying(merged.playing && !merged.error);
    } else {
      this.danmaku.setPlaying(false);
    }
    if (this.embed) this.sendPlayback(merged, true);
    this.updateShell();
    if (!merged.playing || merged.ended || merged.error) {
      void this.reportProgress(merged);
    }
  }

  private onCinemaError(message: string) {
    // 合流/实时混流档位（尤其 HEVC / HDR / 杜比视界）可能不被当前 WebView2 解码：自动退回单文件清晰度重试一次
    const highTierLost =
      !this.mergeDisabledForOpen &&
      !!this.lastPlayInfo &&
      (this.lastPlayInfo.merged || !!this.lastPlayInfo.live) &&
      !!this.currentCard;
    if (highTierLost) {
      const card = this.currentCard!;
      const time = this.cinema.getTime() || this.currentResume || 0;
      if (this.lastPlayback) {
        this.lastPlayback = { ...this.lastPlayback, error: "", playing: false };
      }
      const lostKind = this.lastPlayInfo?.live ? "实时混流" : "合流";
      this.showStageToast(`${lostKind}档位无法在播放器解码（${truncate(message || "未知错误", 24)}），已回退到单文件清晰度`, true);
      this.lastErrorNotified = "";
      // 回退时用 auto 让旧链路挑当前账号可得的最好单文件档位（不修改用户保存的清晰度偏好）
      void this.enterCinema(card, time, {
        autoplay: true,
        fromHost: true,
        sendRoute: false,
        quality: "auto",
        merge: false,
      });
      return;
    }
    const state = this.lastPlayback;
    if (state) {
      const merged: PlaybackState = { ...state, error: message || state.error, playing: false };
      this.lastPlayback = merged;
      this.notifyPlaybackError(merged);
    }
    this.cinemaOv.setError(message);
    this.updateShell();
  }

  private sendPlayback(state: PlaybackState, immediate: boolean) {
    if (!this.embed || !this.wsOpen || !this.ws) return;
    const now = performance.now();
    if (!immediate && now - this.wsLastSent < 380) return;
    this.wsLastSent = now;
    this.ws.send({
      type: "playback",
      bvid: state.bvid,
      video: state.video ?? this.currentCard ?? undefined,
      playing: !!state.playing,
      time: Math.max(0, Number(state.time) || 0),
      duration: Math.max(0, Number(state.duration) || 0),
      quality: state.quality || "",
      error: state.error || "",
      ended: !!state.ended,
    });
  }

  private async reportProgress(state: PlaybackState) {
    if (!state.bvid || !(state.duration > 0.5)) return;
    const progress = Math.max(0, Math.min(state.time, state.duration));
    if (progress < 0.5) return;
    const now = performance.now();
    if (now - this.lastProgressAt < 1800 && !state.ended && state.playing) return;
    this.lastProgressAt = now;
    await api.reportProgress(state.video ?? this.currentCard ?? undefined, state.bvid, progress, state.duration);
  }

  private backToExplore(fromUser: boolean) {
    this.openToken += 1;
    const prev = this.lastPlayback;
    if (prev && prev.bvid) {
      const snap: PlaybackState = {
        ...prev,
        playing: false,
        time: this.cinema.getTime(),
        duration: this.cinema.getDuration() || prev.duration,
      };
      this.lastPlayback = snap;
      void this.reportProgress(snap);
      this.sendPlayback(snap, true);
    }
    this.cinema.pause();
    const wasCinema = this.mode === "cinema";
    this.mode = "explore";
    this.cinemaOv.setVisible(false);
    this.exploreOv.setVisible(true);
    if (wasCinema) this.engine.setActive(this.explore);
    this.danmaku.setPlaying(false);
    this.danmaku.clear();
    if (fromUser) {
      this.sendHost({ type: "stage_route", route: "explore", category: this.category });
    }
    this.updateShell();
  }

  private retryCurrent() {
    if (!this.currentCard) return;
    const resume = this.lastPlayback?.time ?? this.currentResume ?? 0;
    const ok = !this.lastPlayback?.error || resume > 0;
    this.lastErrorNotified = "";
    void this.enterCinema(this.currentCard, ok ? resume : 0, { autoplay: true, fromHost: false, sendRoute: false });
  }

  private openCurrentInBili() {
    const bvid = this.cinema.getInfo()?.video.bvid ?? this.currentCard?.bvid;
    if (!bvid) return;
    window.open(`https://www.bilibili.com/video/${bvid}`, "_blank", "noopener,noreferrer");
  }

  private toggleMute() {
    this.cinema.toggleMute();
    this.cinemaOv.setVolumeState(this.cinema.getVolume(), this.cinema.isMuted());
  }

  private setUserVolume(v: number) {
    const vol = Math.max(0, Math.min(1, v));
    this.cinema.setVolume(vol, false);
    if (vol > 0) this.cinema.setMuted(false);
    this.cinemaOv.setVolumeState(this.cinema.getVolume(), this.cinema.isMuted());
    this.settings.volume = vol;
    if (this.volumeSaveTimer !== null) window.clearTimeout(this.volumeSaveTimer);
    this.volumeSaveTimer = window.setTimeout(() => {
      this.volumeSaveTimer = null;
      void api.patchSettings({ volume: vol }).catch(() => undefined);
    }, 650);
  }

  private toggleCurve() {
    const on = !this.cinema.getCurveTarget();
    this.cinema.setCurve(on);
    this.cinemaOv.setCurve(on);
    if (!this.embed) this.showStageToast(on ? "已切换为 3D 曲面银幕" : "已切换为平面银幕");
  }

  private toggleDanmaku() {
    const next = !this.danmaku.isEnabled();
    this.applyPublicSettings({ ...this.settings, danmaku: next });
    if (!this.embed) this.showStageToast(next ? "弹幕已开启" : "弹幕已关闭");
    void api
      .patchSettings({ danmaku: next })
      .then((snap) => {
        this.settings = { ...this.settings, ...snap.settings, danmaku: next };
        if (this.shell && this.panel === "settings") this.shell.renderSettings(this.settingsPayload());
      })
      .catch(() => undefined);
  }

  /** 舞台炫光快捷开关：关闭 Bloom 辉光后处理与银幕 / 小电视背后光晕，并持久化到设置。 */
  private toggleGlow() {
    const next = !(this.settings.stage_glow !== false);
    this.applyPublicSettings({ ...this.settings, stage_glow: next });
    if (!this.embed) this.showStageToast(next ? "舞台炫光已开启" : "舞台炫光已关闭");
    void api
      .patchSettings({ stage_glow: next })
      .then((snap) => {
        this.settings = { ...this.settings, ...snap.settings, stage_glow: next };
        if (this.shell && this.panel === "settings") this.shell.renderSettings(this.settingsPayload());
      })
      .catch(() => undefined);
  }

  private toggleImmersive() {
    const next = !this.immersive;
    this.setImmersive(next, false);
    if (this.embed) this.sendHost({ type: "request_immersive", value: next });
  }

  private setImmersive(on: boolean, fromHost: boolean) {
    this.immersive = on;
    if (!this.embed) document.documentElement.classList.toggle("immersive-shell", on);
    this.cinemaOv.setImmersive(on);
    this.updateShell();
    window.setTimeout(() => this.engine.resize(), 90);
    void fromHost;
  }

  // ------------------------------------------------------------------
  // 真全屏（独立版 Fullscreen API / 嵌入版交给 CPUI 原生窗口）
  // ------------------------------------------------------------------

  private toggleFullscreen() {
    if (this.embed) {
      this.sendHost({ type: "request_fullscreen", value: !this.fullscreen });
      return;
    }
    if (!this.fullscreen) {
      const el = document.documentElement as HTMLElement & { webkitRequestFullscreen?: () => Promise<void> | void };
      const req = el.requestFullscreen || el.webkitRequestFullscreen;
      if (!req) {
        this.showStageToast("当前浏览器不支持全屏 API", true);
        return;
      }
      try {
        const p = req.call(el) as Promise<void> | void;
        if (p && typeof (p as Promise<void>).catch === "function") {
          (p as Promise<void>).catch(() => {
            this.applyFullscreen(false, false);
            this.showStageToast("浏览器拒绝了全屏请求，请先点击页面再按 F", true);
          });
        }
      } catch {
        this.applyFullscreen(false, false);
        this.showStageToast("进入全屏失败", true);
      }
    } else {
      const exit = document.exitFullscreen || (document as Document & { webkitExitFullscreen?: () => Promise<void> }).webkitExitFullscreen;
      if (document.fullscreenElement && exit) {
        try {
          void Promise.resolve(exit.call(document)).catch(() => undefined);
        } catch {
          /* 忽略退出异常，fullscreenchange 会同步状态 */
        }
      } else {
        this.applyFullscreen(false, false);
      }
    }
  }

  private onFullscreenChange = () => {
    const el = document.fullscreenElement || (document as Document & { webkitFullscreenElement?: Element }).webkitFullscreenElement;
    if (this.embed) return;
    this.applyFullscreen(!!el, true);
  };

  private applyFullscreen(on: boolean, fromHost: boolean) {
    this.fullscreen = on;
    if (!this.embed) {
      document.documentElement.classList.toggle("fs-shell", on);
    }
    this.cinemaOv.setFullscreen(on);
    this.updateShell();
    window.setTimeout(() => this.engine.resize(), 90);
    void fromHost;
  }

  // ------------------------------------------------------------------
  // 下载：状态同步、开始下载、任务操作
  // ------------------------------------------------------------------

  private downloadsPayload() {
    return {
      items: this.downloads.items,
      dir: this.downloads.dir,
      ffmpeg: this.downloads.ffmpeg,
      active: this.downloads.active,
      defaultDir: this.settings.download_dir,
      bvid: this.cinema.getInfo()?.video.bvid ?? this.currentCard?.bvid ?? "",
    };
  }

  private applyDownloads(resp: Partial<DownloadsResponse>) {
    const items = Array.isArray(resp.items) ? resp.items : this.downloads.items;
    const liveActive = items.filter((j) => ["queued", "resolving", "downloading", "merging"].includes(j.status)).length;
    this.downloads = {
      items,
      dir: typeof resp.dir === "string" ? resp.dir : this.downloads.dir,
      ffmpeg: typeof resp.ffmpeg === "boolean" ? resp.ffmpeg : this.downloads.ffmpeg,
      active: typeof resp.active === "number" ? resp.active : liveActive,
    };
    this.downloadsLoaded = true;
    this.syncDownloadUi();
    if (this.downloads.active > 0 || liveActive > 0) this.ensureDownloadPolling();
  }

  private syncDownloadUi() {
    const bvid = this.cinema.getInfo()?.video.bvid ?? this.currentCard?.bvid ?? "";
    this.cinemaOv.setDownloadData({
      bvid,
      jobs: this.downloads.items,
      dir: this.downloads.dir,
      ffmpeg: this.downloads.ffmpeg,
      busy: this.dlBusy,
    });
    if (this.shell && this.panel === "downloads") this.shell.renderDownloads(this.downloadsPayload());
  }

  /** 兜底轮询：WS 广播丢失或断线时仍能保持下载进度更新，全部任务结束后自动停止。 */
  private ensureDownloadPolling() {
    if (this.dlPollTimer !== null) return;
    this.dlPollTimer = window.setInterval(() => {
      void this.refreshDownloads(false, true);
    }, 900);
  }

  private stopDownloadPollingIfIdle() {
    const active = this.downloads.items.some((j) => ["queued", "resolving", "downloading", "merging"].includes(j.status));
    if (!active && this.dlPollTimer !== null) {
      window.clearInterval(this.dlPollTimer);
      this.dlPollTimer = null;
    }
  }

  private async refreshDownloads(showError = false, fromPoll = false) {
    try {
      const resp = await api.downloads();
      this.applyDownloads(resp);
      if (fromPoll) this.stopDownloadPollingIfIdle();
    } catch (err) {
      if (showError) this.showStageToast(`读取下载列表失败：${err instanceof Error ? err.message : "网络错误"}`, true);
      if (fromPoll && this.dlPollTimer !== null) {
        window.clearInterval(this.dlPollTimer);
        this.dlPollTimer = null;
      }
    }
  }

  private async startCurrentDownload(quality: string) {
    const card = this.currentCard;
    if (!card || this.dlBusy) return;
    this.dlBusy = true;
    this.syncDownloadUi();
    try {
      const job = await api.startDownload({
        bvid: card.bvid,
        cid: this.cinema.getInfo()?.video.cid ?? card.cid ?? undefined,
        title: card.title,
        author: card.author,
        cover: card.pic,
        quality,
      });
      this.showStageToast(`已加入下载队列：${truncate(job.title || card.title, 24)}（${job.quality_label || quality}）`);
      await this.refreshDownloads(false);
    } catch (err) {
      this.showStageToast(`创建下载任务失败：${err instanceof Error ? err.message : "网络错误"}`, true);
    } finally {
      this.dlBusy = false;
      this.syncDownloadUi();
    }
  }

  private async handleDownloadAction(action: string, id?: string) {
    try {
      if (action === "open-dir" || action === "reveal") {
        const res = await api.revealDownload(id);
        if (!res.ok) this.showStageToast(`无法打开下载位置：${res.error || "系统拒绝"}`, true);
        return;
      }
      if (action === "remove" || action === "remove-file") {
        if (!id) return;
        const deleteFile = action === "remove-file";
        const resp = await api.removeDownload(id, deleteFile);
        this.applyDownloads(resp);
        this.showStageToast(deleteFile ? "已删除本地文件与记录" : "已移除下载记录");
        return;
      }
      if (action === "cancel" && id) {
        const resp = await api.cancelDownload(id);
        this.applyDownloads(resp);
        this.showStageToast("正在取消下载…");
      } else if (action === "retry" && id) {
        const resp = await api.retryDownload(id);
        this.applyDownloads(resp);
        this.ensureDownloadPolling();
        this.showStageToast("已重新开始下载");
      }
    } catch (err) {
      this.showStageToast(`下载操作失败：${err instanceof Error ? err.message : "网络错误"}`, true);
    }
  }

  // ------------------------------------------------------------------
  // 独立网页版：面板与壳交互
  // ------------------------------------------------------------------

  private setPanel(page: ShellPage) {
    if (this.mode === "cinema" && this.lastPlayback?.playing) this.cinema.pause();
    this.panel = page;
    this.stageRoot.classList.add("has-panel");
    this.engine.setPaused(true);
    this.updateShell();
  }

  private closePanelInternal() {
    if (!this.panel) return;
    this.panel = null;
    this.shell?.closePanel();
    this.stageRoot.classList.remove("has-panel");
    this.engine.setPaused(false);
    this.exploreOv.setVisible(this.mode === "explore");
    this.cinemaOv.setVisible(this.mode === "cinema");
    this.updateShell();
    this.engine.resize();
  }

  private handleNav(page: ShellPage) {
    if (this.embed) return;
    if (page === "explore") {
      this.showExplore(this.category, false);
      return;
    }
    if (page === "watch") {
      if (this.panel) {
        const resume = this.lastPlayback?.time ?? 0;
        if (this.currentCard) {
          void this.enterCinema(this.currentCard, resume, { autoplay: true, fromHost: false, sendRoute: false });
        } else {
          this.closePanelInternal();
          this.showStageToast("还没有播放中的视频，先去星轨画廊挑一张卡片吧");
        }
        return;
      }
      if (this.mode !== "cinema") {
        if (this.currentCard && this.lastPlayback) {
          void this.enterCinema(this.currentCard, this.lastPlayback.time || 0, { autoplay: true, fromHost: false, sendRoute: false });
        } else {
          this.showStageToast("还没有播放中的视频，先去星轨画廊挑一张卡片吧");
          this.updateShell();
        }
      }
      return;
    }
    if (page === "search") {
      this.setPanel("search");
      this.shell?.renderSearch({
        keyword: this.search.keyword,
        loading: this.search.loading,
        error: this.search.error,
        page: this.search.page,
        resp: this.search.resp,
      });
      return;
    }
    if (page === "favorites") {
      void this.openFavoritesPanel();
      return;
    }
    if (page === "history") {
      void this.openHistoryPanel();
      return;
    }
    if (page === "downloads") {
      void this.openDownloadsPanel();
      return;
    }
    if (page === "settings") {
      void this.openSettingsPanel();
    }
  }

  private async openDownloadsPanel() {
    if (!this.shell) return;
    this.setPanel("downloads");
    this.shell.renderDownloads(this.downloadsPayload());
    await this.refreshDownloads(false);
    if (this.panel === "downloads") this.shell.renderDownloads(this.downloadsPayload());
  }

  private async openFavoritesPanel() {
    if (!this.shell) return;
    this.setPanel("favorites");
    this.shell.renderFavorites(this.favorites);
    try {
      const snap = await api.state();
      if (this.panel === "favorites") this.applySnapshot(snap);
    } catch {
      /* 保留本地缓存 */
    }
  }

  private async openHistoryPanel() {
    if (!this.shell) return;
    this.setPanel("history");
    this.shell.renderHistory(this.history);
    try {
      const snap = await api.state();
      if (this.panel === "history") this.applySnapshot(snap);
    } catch {
      /* 保留本地缓存 */
    }
  }

  private async openSettingsPanel() {
    if (!this.shell) return;
    this.setPanel("settings");
    this.shell.renderSettings(this.settingsPayload());
    try {
      const snap = await api.state();
      if (this.panel === "settings") this.applySnapshot(snap);
    } catch {
      /* 保留本地缓存 */
    }
  }

  private async runSearch(keyword: string, page: number) {
    if (!this.shell) return;
    const kw = keyword.trim();
    if (!kw) return;
    this.searchToken += 1;
    const token = this.searchToken;
    const sameKw = this.search.keyword === kw;
    this.search = {
      keyword: kw,
      page,
      resp: sameKw ? this.search.resp : null,
      loading: true,
      error: "",
    };
    this.setPanel("search");
    this.shell.setSearchInputValue(kw);
    this.shell.renderSearch({
      keyword: kw,
      loading: true,
      error: "",
      page,
      resp: sameKw ? this.search.resp : null,
    });
    try {
      const resp = await api.search(kw, page);
      if (token !== this.searchToken) return;
      this.search = { keyword: kw, page: resp.page || page, resp, loading: false, error: "" };
      if (this.panel === "search") {
        this.shell.renderSearch({
          keyword: kw,
          loading: false,
          error: "",
          page: this.search.page,
          resp,
        });
      }
      this.updateShell();
    } catch (err) {
      if (token !== this.searchToken) return;
      const msg = err instanceof Error ? err.message : "网络错误";
      this.search = { keyword: kw, page, resp: null, loading: false, error: msg };
      if (this.panel === "search") {
        this.shell.renderSearch({ keyword: kw, loading: false, error: msg, page, resp: null });
      }
      this.updateShell();
    }
  }

  private handlePlayCardFromPanel(card: VideoCard, origin: "search" | "favorites" | "history", resume?: number) {
    let list: VideoCard[] = [];
    if (origin === "search") list = this.search.resp?.items ?? [];
    else if (origin === "favorites") list = this.favorites.slice();
    else list = this.history.map((h) => h.video);
    if (list.length > 0) {
      this.queue = list;
      const idx = list.findIndex((v) => v.bvid === card.bvid);
      this.queueIndex = idx >= 0 ? idx : 0;
    } else {
      this.queue = [card];
      this.queueIndex = 0;
    }
    this.closePanelInternal();
    void this.enterCinema(card, resume ?? 0, { autoplay: true, fromHost: false, sendRoute: false });
  }

  private handleRefresh() {
    if (this.panel === "search") {
      if (this.search.keyword) void this.runSearch(this.search.keyword, this.search.page);
      return;
    }
    if (this.panel === "favorites") {
      void this.openFavoritesPanel();
      return;
    }
    if (this.panel === "history") {
      void this.openHistoryPanel();
      return;
    }
    if (this.panel === "settings") {
      void this.openSettingsPanel();
      return;
    }
    if (this.mode === "cinema" && this.currentCard) {
      const resume = this.cinema.getTime();
      if (!this.embed) this.showStageToast("正在重新载入 3D 放映厅…");
      void this.enterCinema(this.currentCard, resume, { autoplay: true, fromHost: false, sendRoute: false });
      return;
    }
    if (!this.embed) this.showStageToast("正在刷新星轨画廊…");
    void this.loadFeed(this.category, true);
  }

  private handleShellPlayToggle() {
    if (this.mode === "cinema") {
      this.cinema.togglePlay();
      return;
    }
    if (this.currentCard && this.lastPlayback) {
      void this.enterCinema(this.currentCard, this.lastPlayback.time || 0, {
        autoplay: true,
        fromHost: false,
        sendRoute: false,
      });
    } else {
      this.showStageToast("还没有播放中的视频，先去星轨画廊挑一张卡片吧");
    }
  }

  private handleShellPrev() {
    if (this.mode === "cinema") {
      const t = this.cinema.getTime();
      if (t > 3 || this.queue.length <= 1) {
        this.cinema.seek(0);
        return;
      }
      this.queueStep(-1);
      return;
    }
    if (this.currentCard && this.lastPlayback) {
      if ((this.lastPlayback.time || 0) > 3) {
        void this.enterCinema(this.currentCard, 0, { autoplay: true, fromHost: false, sendRoute: false });
      } else {
        this.queueStep(-1);
      }
    }
  }

  private handleShellNext() {
    this.queueStep(1);
  }

  private queueStep(delta: number) {
    if (this.queue.length <= 1) {
      this.showStageToast("播放队列里只有一个视频");
      return;
    }
    this.queueIndex = (this.queueIndex + delta + this.queue.length) % this.queue.length;
    const card = this.queue[this.queueIndex];
    if (card) void this.enterCinema(card, 0, { autoplay: true, fromHost: false, sendRoute: false });
  }

  private handleShellSeek(f: number) {
    if (this.mode === "cinema") {
      const total = this.cinema.getDuration() || 0;
      if (total > 0) this.cinema.seek(f * total);
    } else if (this.currentCard && this.lastPlayback) {
      const total = this.lastPlayback.duration || this.currentCard.duration || 0;
      if (total <= 0) return;
      void this.enterCinema(this.currentCard, f * total, { autoplay: false, fromHost: false, sendRoute: false });
    }
  }

  private async removeFavorite(card: VideoCard) {
    this.favorites = this.favorites.filter((v) => v.bvid !== card.bvid);
    this.refreshFavoriteUi();
    this.shell?.renderFavorites(this.favorites);
    this.updateShell();
    try {
      const snap = await api.setFavorite(card, false);
      this.applySnapshot(snap);
      this.showStageToast("已取消收藏");
    } catch (err) {
      this.showStageToast(`取消收藏失败：${err instanceof Error ? err.message : "网络错误"}`, true);
    }
  }

  private async clearFavorites() {
    const list = this.favorites.slice();
    try {
      await Promise.all(list.map((v) => api.setFavorite(v, false)));
      const snap = await api.state();
      this.applySnapshot(snap);
      this.showStageToast("收藏夹已清空");
    } catch (err) {
      this.showStageToast(`清空失败：${err instanceof Error ? err.message : "网络错误"}`, true);
    }
  }

  private async removeHistory(bvid: string) {
    this.history = this.history.filter((h) => h.video.bvid !== bvid);
    this.shell?.renderHistory(this.history);
    this.updateShell();
    try {
      const snap = await api.removeHistoryItem(bvid);
      this.applySnapshot(snap);
    } catch (err) {
      this.showStageToast(`删除失败：${err instanceof Error ? err.message : "网络错误"}`, true);
    }
  }

  private async clearHistory() {
    this.history = [];
    this.shell?.renderHistory(this.history);
    this.updateShell();
    try {
      const snap = await api.clearHistory();
      this.applySnapshot(snap);
      this.showStageToast("观看历史已清空");
    } catch (err) {
      this.showStageToast(`清空失败：${err instanceof Error ? err.message : "网络错误"}`, true);
    }
  }

  // ------------------------------------------------------------------
  // 独立版壳同步
  // ------------------------------------------------------------------

  private buildPlayerState(): PlayerBarState {
    const v = this.currentCard ?? this.lastPlayback?.video ?? null;
    const st = this.lastPlayback;
    const inCinema = this.mode === "cinema";
    return {
      video: v,
      playing: inCinema && !!st?.playing,
      time: inCinema ? st?.time ?? 0 : st?.time ?? 0,
      duration: st?.duration || v?.duration || 0,
      quality: st?.quality || "高清 720P",
      favorite: v ? this.isFavorite(v.bvid) : false,
      ended: !!st?.ended,
      error: st?.error || undefined,
    };
  }

  private updateShellPlayer() {
    if (!this.shell) return;
    this.shell.updatePlayer(this.buildPlayerState());
  }

  private updateShell() {
    if (!this.shell) return;
    const page: ShellPage = this.panel ?? (this.mode === "cinema" ? "watch" : "explore");
    let title = "发现 3D";
    let subtitle = "";
    switch (page) {
      case "explore":
        title = "发现 3D";
        subtitle = `星轨画廊 · ${categoryLabel(this.category)} · ${categoryBlurb(this.category)}`;
        break;
      case "watch": {
        title = "3D 放映厅";
        const t = this.lastPlayback?.video?.title ?? this.currentCard?.title;
        subtitle = `曲面巨幕 · 粒子光场 · ${t ? truncate(t, 28) : "尚未选择视频"}`;
        break;
      }
      case "search":
        title = "搜索";
        subtitle = this.search.keyword
          ? `“${truncate(this.search.keyword, 22)}” · 第 ${this.search.page} 页`
          : "输入关键词，搜索 B 站视频";
        break;
      case "favorites":
        title = "我的收藏";
        subtitle = `${this.favorites.length} 个视频 · 保存在本机，随时回到 3D 放映厅`;
        break;
      case "history":
        title = "观看历史";
        subtitle = `${this.history.length} 条观看记录 · 进度由 3D 放映厅实时回传`;
        break;
      case "settings":
        title = "设置";
        subtitle = "账号登录态 · 3D 舞台画质 · 下载目录 · 关于";
        break;
      case "downloads": {
        title = "下载管理";
        const active = this.downloads.items.filter((j) => ["queued", "resolving", "downloading", "merging"].includes(j.status)).length;
        subtitle = `${this.downloads.items.length} 个任务${active ? ` · ${active} 个进行中` : ""} · ${this.downloads.ffmpeg ? "支持 DASH 音视频合流" : "未检测到 ffmpeg（仅单文件直下）"}`;
        break;
      }
    }
    this.shell.updateChrome({
      page,
      category: this.category,
      title,
      subtitle,
      favoritesCount: this.favorites.length,
      historyCount: this.history.length,
      downloadsCount: this.downloads.items.length,
      immersive: this.immersive,
      player: this.buildPlayerState(),
    });
    if (this.panel === "search") this.shell.setSearchInputValue(this.search.keyword);
  }

  // ------------------------------------------------------------------
  // 主循环
  // ------------------------------------------------------------------

  private startUiLoop() {
    let last = performance.now();
    const tick = (now: number) => {
      this.raf = requestAnimationFrame(tick);
      const dt = Math.min(0.05, Math.max(0.001, (now - last) / 1000));
      last = now;
      this.danmaku.tick(dt);
      if (this.mode !== "cinema" || this.panel) return;
      const phone = this.lastPlayback;
      if (!phone || !phone.bvid) return;
      const snap = this.cinema.snapshot();
      if (!snap.bvid) return;
      const merged: PlaybackState = { ...snap, video: this.currentCard ?? snap.video };
      this.lastPlayback = merged;

      this.uiAccum += dt;
      if (this.uiAccum >= 0.08) {
        this.uiAccum = 0;
        this.cinemaOv.setState(merged, this.cinema.isBuffering(), this.cinema.isLoading());
        this.shell?.updatePlayer(this.buildPlayerState());
      }

      // 向 CPUI 宿主发送播放心跳
      this.wsAccum += dt;
      if (this.wsAccum >= 0.45) {
        this.wsAccum = 0;
        if (merged.playing) this.sendPlayback(merged, false);
      }

      // 定时回传进度到本地后端
      if (merged.playing && merged.duration > 0) {
        this.progressAccum += dt;
        if (this.progressAccum >= 5) {
          this.progressAccum = 0;
          void this.reportProgress(merged);
        }
      }
    };
    this.raf = requestAnimationFrame(tick);
  }

  // ------------------------------------------------------------------
  // 键盘 & Toast
  // ------------------------------------------------------------------

  private onKeyDown = (e: KeyboardEvent) => {
    const t = e.target as HTMLElement | null;
    if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || t.isContentEditable)) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k" && this.shell) {
      e.preventDefault();
      this.closePanelInternal();
      this.shell.focusSearch();
      return;
    }
    if (this.panel) {
      if (e.key === "Escape") {
        e.preventDefault();
        this.closePanelInternal();
      }
      return;
    }
    const isButton = !!t && (t.tagName === "BUTTON" || t.tagName === "A");
    if (this.mode === "explore") {
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        this.explore.prev();
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        this.explore.next();
      } else if (e.key === "Enter" || e.key === " ") {
        if (isButton) return;
        e.preventDefault();
        if (!e.repeat) this.openFromGallery();
      }
      return;
    }
    if (this.mode === "cinema") {
      if (e.key === " ") {
        if (isButton) return;
        e.preventDefault();
        this.cinema.togglePlay();
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        this.cinema.seekBy(-5);
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        this.cinema.seekBy(5);
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        this.setUserVolume(this.cinema.getVolume() + 0.05);
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        this.setUserVolume(this.cinema.getVolume() - 0.05);
      } else if (e.key === "c" || e.key === "C") {
        e.preventDefault();
        this.toggleCurve();
      } else if (e.key === "d" || e.key === "D") {
        e.preventDefault();
        this.toggleDanmaku();
      } else if (e.key === "f" || e.key === "F") {
        e.preventDefault();
        this.toggleFullscreen();
      } else if (e.key === "i" || e.key === "I") {
        e.preventDefault();
        this.toggleImmersive();
      } else if (e.key === "m" || e.key === "M") {
        e.preventDefault();
        this.toggleMute();
      } else if (e.key === "Escape") {
        e.preventDefault();
        if (this.cinemaOv.closeMenus()) {
          /* 先关闭清晰度菜单 / 弹幕设置 / 下载弹层 */
        } else if (this.fullscreen) {
          if (this.embed) this.toggleFullscreen();
          else if (document.fullscreenElement) void document.exitFullscreen().catch(() => undefined);
          else this.applyFullscreen(false, false);
        } else if (this.immersive) this.toggleImmersive();
        else this.backToExplore(true);
      }
    }
  };

  private showStageToast(message: string, error = false) {
    const el = document.createElement("div");
    el.className = `stage-toast${error ? " error" : ""}`;
    el.textContent = message;
    this.stageRoot.appendChild(el);
    requestAnimationFrame(() => el.classList.add("show"));
    window.setTimeout(() => {
      el.classList.remove("show");
      window.setTimeout(() => el.remove(), 320);
    }, 2600);
  }

  dispose() {
    cancelAnimationFrame(this.raf);
    this.resizeObs?.disconnect();
    window.removeEventListener("keydown", this.onKeyDown);
    document.removeEventListener("fullscreenchange", this.onFullscreenChange);
    document.removeEventListener("webkitfullscreenchange", this.onFullscreenChange as EventListener);
    if (this.dlPollTimer !== null) window.clearInterval(this.dlPollTimer);
    this.ws?.close();
    this.eventWs?.close();
    this.danmaku.clear();
    this.cinema.dispose();
    this.explore.dispose();
    this.engine.dispose();
  }
}