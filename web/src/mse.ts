/**
 * DASH 实时混流播放器：用 Media Source Extensions 把 `/api/live/<id>.mp4` 的 fragmented MP4 边收边喂给 `<video>`。
 *
 * - 后端 ffmpeg 仍在实时混流时，fetch 流随文件增长持续到达，MSE 边追加边解码，首帧立即呈现；
 * - 提前设置 `MediaSource.duration` 为计划时长，使播放条显示完整时长，拖动到未缓冲区域时浏览器等待数据追上来；
 * - 不支持的编码（`MediaSource.isTypeSupported` 返回 false）由调用方回退到等待缓存完成的旧链路。
 */
export interface MseLiveCallbacks {
  onError?: (message: string) => void;
}

/** 当前 WebView / 浏览器是否支持该 MSE MIME 串。 */
export function isLiveMseSupported(mime: string | undefined | null): boolean {
  const m = (mime || "").trim();
  if (!m) return false;
  if (typeof window === "undefined" || typeof MediaSource === "undefined") return false;
  if (typeof MediaSource.isTypeSupported !== "function") return false;
  try {
    return MediaSource.isTypeSupported(m);
  } catch {
    return false;
  }
}

export class MseLivePlayer {
  private source: MediaSource | null = null;
  private objectUrl = "";
  private sourceBuffer: SourceBuffer | null = null;
  private abortCtrl: AbortController | null = null;
  private queue: Uint8Array[] = [];
  private appending = false;
  private networkDone = false;
  private streamEnded = false;
  private stopped = false;
  private failed = false;
  private callbacks: MseLiveCallbacks = {};

  constructor(private readonly video: HTMLVideoElement) {}

  /** 启动实时混流播放：设置 `<video>.src` 为 MediaSource 对象地址并开始拉取流。不支持时返回 false。 */
  start(url: string, mime: string, duration: number, callbacks: MseLiveCallbacks = {}): boolean {
    if (!isLiveMseSupported(mime)) return false;
    this.stop();
    this.stopped = false;
    this.failed = false;
    this.appending = false;
    this.networkDone = false;
    this.streamEnded = false;
    this.queue = [];
    this.callbacks = callbacks;

    const ms = new MediaSource();
    this.source = ms;
    this.objectUrl = URL.createObjectURL(ms);
    const v = this.video;
    v.src = this.objectUrl;
    ms.addEventListener(
      "sourceopen",
      () => {
        if (this.stopped || this.source !== ms) return;
        void this.open(url, mime, duration);
      },
      { once: true },
    );
    return true;
  }

  private async open(url: string, mime: string, duration: number) {
    const ms = this.source;
    if (!ms || this.stopped) return;
    try {
      if (duration > 0 && Number.isFinite(duration)) {
        try {
          // 提前写入计划时长：loadedmetadata 起播放条即为全片时长，可拖动到未缓冲区域等待数据追上
          ms.duration = duration;
        } catch {
          /* 个别实现要求先 append 才能设置时长，忽略 */
        }
      }
      const sb = ms.addSourceBuffer(mime);
      this.sourceBuffer = sb;
      sb.addEventListener("updateend", () => {
        this.appending = false;
        this.pump();
      });
      sb.addEventListener("error", () => {
        this.fail("实时混流媒体追加失败");
      });
    } catch (err) {
      this.fail(err instanceof Error ? `浏览器无法创建实时混流缓冲：${err.message}` : "浏览器无法创建实时混流缓冲");
      return;
    }

    const ctrl = new AbortController();
    this.abortCtrl = ctrl;
    try {
      const res = await fetch(url, { signal: ctrl.signal, cache: "no-store" });
      if (this.stopped) return;
      if (!res.ok || !res.body) {
        throw new Error(`实时混流流请求失败（HTTP ${res.status}）`);
      }
      const reader = res.body.getReader();
      while (!this.stopped) {
        const { done, value } = await reader.read();
        if (done) break;
        if (value && value.byteLength > 0) {
          this.queue.push(value);
          this.pump();
          // 背压：追加跟不上时稍等，避免把整部视频堆进内存
          while (!this.stopped && this.queue.length >= 32) {
            await new Promise<void>((resolve) => window.setTimeout(resolve, 12));
          }
        }
      }
      if (this.stopped) return;
      this.networkDone = true;
      this.pump();
    } catch (err) {
      if (this.stopped) return;
      if (err instanceof DOMException && err.name === "AbortError") return;
      this.fail(err instanceof Error ? err.message : "实时混流流中断");
    }
  }

  private pump() {
    if (this.stopped || this.failed) return;
    const ms = this.source;
    const sb = this.sourceBuffer;
    if (!ms || !sb || this.appending) return;
    if (sb.updating) {
      // 有 remove 等操作在排队，其 updateend 会重新驱动 pump
      this.appending = true;
      return;
    }
    if (this.queue.length === 0) {
      if (this.networkDone && !this.streamEnded && ms.readyState === "open") {
        this.streamEnded = true;
        try {
          ms.endOfStream();
        } catch {
          /* 时长未定等情况下忽略，已缓冲内容仍可播完 */
        }
      }
      return;
    }
    const chunk = this.queue[0];
    try {
      sb.appendBuffer(chunk as unknown as BufferSource);
      this.queue.shift();
      this.appending = true;
    } catch (err) {
      if (err instanceof DOMException && err.name === "QuotaExceededError" && this.evictOldBuffer()) {
        this.appending = true;
        return;
      }
      this.fail(err instanceof Error ? `追加实时混流数据失败：${err.message}` : "追加实时混流数据失败");
    }
  }

  /** MSE 缓冲配额不足时丢弃当前播放点 30 秒之前的数据后重试。 */
  private evictOldBuffer(): boolean {
    const sb = this.sourceBuffer;
    if (!sb) return false;
    try {
      const buffered = sb.buffered;
      if (buffered.length === 0) return false;
      const start = buffered.start(0);
      const cutoff = Math.max(0, (this.video.currentTime || 0) - 30);
      if (cutoff - start < 5) return false;
      sb.remove(start, cutoff);
      return true;
    } catch {
      return false;
    }
  }

  private fail(message: string) {
    if (this.stopped || this.failed) return;
    this.failed = true;
    try {
      this.abortCtrl?.abort();
    } catch {
      /* ignore */
    }
    this.callbacks.onError?.(message);
  }

  /** 停止拉取并释放 MediaSource 对象地址（调用方随后会切换或清空 `<video>` 的 src）。 */
  stop() {
    this.stopped = true;
    try {
      this.abortCtrl?.abort();
    } catch {
      /* ignore */
    }
    this.abortCtrl = null;
    this.sourceBuffer = null;
    this.source = null;
    this.queue = [];
    this.appending = false;
    this.networkDone = false;
    this.streamEnded = false;
    this.failed = false;
    if (this.objectUrl) {
      try {
        URL.revokeObjectURL(this.objectUrl);
      } catch {
        /* ignore */
      }
      this.objectUrl = "";
    }
  }
}