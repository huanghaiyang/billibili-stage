import type {
  CategoryGroup,
  CommentsResponse,
  DownloadJob,
  DownloadRequest,
  DownloadsResponse,
  FeedResponse,
  MergeProgress,
  PlayInfo,
  RelatedResponse,
  SearchResponse,
  SettingsPatch,
  StateSnapshot,
  VideoCard,
  VideoDetail,
} from "./types";

export class ApiError extends Error {
  status: number;
  constructor(message: string, status: number) {
    super(message);
    this.name = "ApiError";
    this.status = status;
  }
}

async function request<T>(path: string, init?: RequestInit, timeoutMs = 25000): Promise<T> {
  const ctrl = new AbortController();
  const timer = window.setTimeout(() => ctrl.abort(), timeoutMs);
  try {
    const res = await fetch(path, { ...init, signal: ctrl.signal, cache: "no-store" });
    if (!res.ok) {
      let message = `请求失败（HTTP ${res.status}）`;
      try {
        const data = (await res.json()) as { error?: string };
        if (data && typeof data.error === "string" && data.error) message = data.error;
      } catch {
        /* 非 JSON 错误响应 */
      }
      throw new ApiError(message, res.status);
    }
    return (await res.json()) as T;
  } catch (err) {
    if (err instanceof ApiError) throw err;
    if (err instanceof DOMException && err.name === "AbortError") {
      throw new ApiError("请求超时，请检查网络后重试", 0);
    }
    throw new ApiError(err instanceof Error ? err.message : "网络错误", 0);
  } finally {
    window.clearTimeout(timer);
  }
}

function jsonBody(method: string, body: unknown): RequestInit {
  return {
    method,
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  };
}

export function imgUrl(pic: string, w = 640, h = 360): string {
  if (!pic) return "";
  return `/api/img?u=${encodeURIComponent(pic)}&w=${w}&h=${h}`;
}

export const api = {
  health: () => request<{ ok: boolean; version: string; port: number }>("/api/health", undefined, 6000),
  categories: () => request<{ groups: CategoryGroup[] }>("/api/categories", undefined, 8000),
  feed: (category: string, refresh = false) =>
    request<FeedResponse>(
      `/api/feed?category=${encodeURIComponent(category)}${refresh ? "&refresh=1" : ""}`,
      undefined,
      20000,
    ),
  search: (q: string, page = 1) =>
    request<SearchResponse>(`/api/search?q=${encodeURIComponent(q)}&page=${page}`, undefined, 25000),
  video: (bvid: string) => request<VideoDetail>(`/api/video?bvid=${encodeURIComponent(bvid)}`, undefined, 18000),
  play: (bvid: string, cid?: number, quality?: string, merge = true) =>
    request<PlayInfo>(
      `/api/play?bvid=${encodeURIComponent(bvid)}${cid ? `&cid=${cid}` : ""}${
        quality ? `&quality=${encodeURIComponent(quality)}` : ""
      }${merge ? "&merge=1" : ""}`,
      undefined,
      30000,
    ),
  mergeStatus: (id: string) =>
    request<MergeProgress>(`/api/merge/${encodeURIComponent(id)}`, undefined, 12000),
  related: (bvid: string) => request<RelatedResponse>(`/api/related?bvid=${encodeURIComponent(bvid)}`, undefined, 15000),
  comments: (params: { aid?: number; bvid?: string }) => {
    const q = params.aid
      ? `aid=${params.aid}`
      : `bvid=${encodeURIComponent(params.bvid ?? "")}`;
    return request<CommentsResponse>(`/api/comments?${q}`, undefined, 15000);
  },
  state: () => request<StateSnapshot>("/api/state", undefined, 10000),
  patchSettings: (patch: SettingsPatch) => request<StateSnapshot>("/api/settings", jsonBody("POST", patch), 30000),
  setFavorite: (video: VideoCard, favorited: boolean) =>
    request<StateSnapshot>("/api/favorites", jsonBody("POST", { video, favorited }), 10000),
  reportProgress: (video: VideoCard | undefined, bvid: string, progress: number, duration: number) =>
    request<{ ok: boolean }>(
      "/api/progress",
      jsonBody("POST", { video: video ?? null, bvid, progress, duration }),
      8000,
    ).catch(() => ({ ok: false })),
  clearHistory: () => request<StateSnapshot>("/api/history", { method: "DELETE" }, 10000),
  removeHistoryItem: (bvid: string) =>
    request<StateSnapshot>(`/api/history/item?bvid=${encodeURIComponent(bvid)}`, { method: "DELETE" }, 10000),
  downloads: () => request<DownloadsResponse>("/api/downloads", undefined, 12000),
  startDownload: (req: DownloadRequest) =>
    request<DownloadJob>("/api/downloads", jsonBody("POST", req), 30000),
  cancelDownload: (id: string) =>
    request<DownloadsResponse>("/api/downloads/cancel", jsonBody("POST", { id }), 12000),
  retryDownload: (id: string) =>
    request<DownloadsResponse>("/api/downloads/retry", jsonBody("POST", { id }), 12000),
  removeDownload: (id: string, deleteFile = false) =>
    request<DownloadsResponse>("/api/downloads/remove", jsonBody("POST", { id, delete_file: deleteFile }), 12000),
  revealDownload: (id?: string) =>
    request<{ ok: boolean; dir?: string; error?: string }>("/api/downloads/reveal", jsonBody("POST", { id }), 8000),
};

export type WsStatus = "connecting" | "open" | "closed";

/** 与 Rust 本地服务 /ws 的极简重连 WebSocket 客户端。 */
export class WsClient {
  private ws: WebSocket | null = null;
  private retry = 0;
  private timer: number | null = null;
  private closedByUser = false;
  onMessage: (data: any) => void = () => {};
  onStatus: (status: WsStatus) => void = () => {};

  constructor(private readonly url: string) {}

  connect() {
    this.closedByUser = false;
    this.open();
  }

  private open() {
    this.onStatus("connecting");
    let sock: WebSocket;
    try {
      sock = new WebSocket(this.url);
    } catch {
      this.scheduleReconnect();
      return;
    }
    this.ws = sock;
    sock.onopen = () => {
      this.retry = 0;
      this.onStatus("open");
    };
    sock.onmessage = (ev) => {
      try {
        this.onMessage(JSON.parse(String(ev.data)));
      } catch {
        /* 忽略非 JSON 帧 */
      }
    };
    sock.onclose = () => {
      if (this.ws === sock) this.ws = null;
      this.onStatus("closed");
      if (!this.closedByUser) this.scheduleReconnect();
    };
    sock.onerror = () => {
      try {
        sock.close();
      } catch {
        /* ignore */
      }
    };
  }

  private scheduleReconnect() {
    if (this.timer !== null) return;
    const delay = Math.min(5000, 500 * Math.pow(1.6, this.retry++));
    this.timer = window.setTimeout(() => {
      this.timer = null;
      if (!this.closedByUser) this.open();
    }, delay);
  }

  send(payload: unknown): boolean {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(payload));
      return true;
    }
    return false;
  }

  close() {
    this.closedByUser = true;
    if (this.timer !== null) {
      window.clearTimeout(this.timer);
      this.timer = null;
    }
    this.ws?.close();
    this.ws = null;
  }
}

export function wsUrl(): string {
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  return `${proto}//${location.host}/ws`;
}