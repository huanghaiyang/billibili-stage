/**
 * DASH 实时混流播放器：用 Media Source Extensions 把 `/api/live/<id>.mp4` 的 fragmented MP4 边收边喂给 `<video>`。
 *
 * - 后端 ffmpeg 仍在实时混流时，fetch 流随文件增长持续到达，MSE 边追加边解码，首帧立即呈现；
 * - 提前设置 `MediaSource.duration` 为计划时长，使播放条显示完整时长，拖动到未缓冲区域时浏览器等待数据追上来；
 * - 主动流控：只向前缓存有限时长（默认 30 秒）并限制估算缓冲体积（默认 96 MiB），超出时暂停拉取/追加
 *   （HTTP 背压让后端文件留在磁盘里，不会丢数据），同时回收播放点之前的旧缓冲，避免高码率 4K/HDR 档位
 *   把浏览器 MSE SourceBuffer 配额撑爆（`QuotaExceededError: The SourceBuffer is full`）；
 * - 配额不足时先尽力回收旧缓冲并动态调低水位，必要时等播放推进后再重试，而不是直接失败回退；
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

/** 缓冲水位（字节）：超过 SOFT 开始回收播放点之前的旧数据；接近 HARD 暂停追加，等播放消费后再继续。 */
const SOFT_BUFFER_BYTES = 64 * 1024 * 1024;
const HARD_BUFFER_BYTES = 96 * 1024 * 1024;
/** 播放点之前保留的缓冲秒数（正常回收 / 配额紧张时激进回收）。 */
const KEEP_BEHIND_SECONDS = 12;
const AGGRESSIVE_KEEP_BEHIND_SECONDS = 1;
/** 向前最多缓存的秒数：避免缓冲过大，也缩短拖动到未缓冲区域的等待。 */
const MAX_AHEAD_SECONDS = 30;
/** 缓冲已接近硬上限时，至少还要保留的前方秒数；低于它宁可先追加也不让播放断粮。 */
const MIN_AHEAD_SECONDS = 2;
/** 拉取队列上限：追加被流控暂停时，队列满后停止读取 fetch（HTTP 背压）。 */
const MAX_QUEUE_CHUNKS = 16;
const MAX_QUEUE_BYTES = 8 * 1024 * 1024;

export class MseLivePlayer {
  private source: MediaSource | null = null;
  private objectUrl = "";
  private sourceBuffer: SourceBuffer | null = null;
  private abortCtrl: AbortController | null = null;
  private queue: Uint8Array[] = [];
  private queueBytes = 0;
  private appending = false;
  private networkDone = false;
  private streamEnded = false;
  private stopped = false;
  private failed = false;
  private callbacks: MseLiveCallbacks = {};
  /** 估算的 SourceBuffer 已缓冲字节数（追加时累加，回收时按时间占比扣减）。 */
  private bufferedBytes = 0;
  private quotaBlocked = false;
  /** 动态水位：遇到配额错误后下调，避免再次顶到浏览器配额。 */
  private maxAheadSeconds = MAX_AHEAD_SECONDS;
  private softBufferBytes = SOFT_BUFFER_BYTES;
  private hardBufferBytes = HARD_BUFFER_BYTES;
  private onMediaEvent: (() => void) | null = null;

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
    this.quotaBlocked = false;
    this.queue = [];
    this.queueBytes = 0;
    this.bufferedBytes = 0;
    this.maxAheadSeconds = MAX_AHEAD_SECONDS;
    this.softBufferBytes = SOFT_BUFFER_BYTES;
    this.hardBufferBytes = HARD_BUFFER_BYTES;
    this.callbacks = callbacks;

    const ms = new MediaSource();
    this.source = ms;
    this.objectUrl = URL.createObjectURL(ms);
    const v = this.video;
    // 播放推进 / 拖动 / 起播时重新驱动缓冲：流控暂停或配额受限后靠这些事件恢复追加
    const onMedia = () => this.pump();
    this.onMediaEvent = onMedia;
    for (const ev of ["timeupdate", "seeking", "seeked", "play", "playing", "progress"] as const) {
      v.addEventListener(ev, onMedia);
    }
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
          this.queueBytes += value.byteLength;
          this.pump();
          // 背压：追加受流控暂停或跟不上时停止读取 fetch，让后端文件保留在磁盘里，恢复后从同一位置继续
          while (
            !this.stopped &&
            (this.queue.length >= MAX_QUEUE_CHUNKS || this.queueBytes >= MAX_QUEUE_BYTES)
          ) {
            await new Promise<void>((resolve) => window.setTimeout(resolve, 15));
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

  /** 当前 SourceBuffer 已缓冲区间信息（秒）。 */
  private bufferedWindow(): { start: number; end: number } {
    const sb = this.sourceBuffer;
    if (!sb) return { start: 0, end: 0 };
    try {
      const b = sb.buffered;
      if (b.length === 0) return { start: 0, end: 0 };
      return { start: b.start(0), end: b.end(b.length - 1) };
    } catch {
      return { start: 0, end: 0 };
    }
  }

  private pump() {
    if (this.stopped || this.failed) return;
    const ms = this.source;
    const sb = this.sourceBuffer;
    if (!ms || !sb) return;
    if (this.appending) return;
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

    const ct = Number.isFinite(this.video.currentTime) ? this.video.currentTime : 0;
    const win = this.bufferedWindow();
    const ahead = win.end - ct;

    // 1) 缓冲超过软水位：回收播放点之前的旧数据，给后续追加腾出配额
    if (this.bufferedBytes > this.softBufferBytes) {
      const keepBehind = this.quotaBlocked ? AGGRESSIVE_KEEP_BEHIND_SECONDS : KEEP_BEHIND_SECONDS;
      const cutoff = ct - keepBehind;
      if (cutoff > win.start + 0.5 && this.evictBefore(cutoff)) {
        this.appending = true;
        return;
      }
    }

    // 2) 流控：前方缓冲已够多，或再加一块就顶到硬上限 → 暂停追加，等播放推进（timeupdate）再继续
    if (ahead > this.maxAheadSeconds) return;
    const nextBytes = this.queue[0]?.byteLength ?? 0;
    if (this.bufferedBytes + nextBytes > this.hardBufferBytes && ahead > MIN_AHEAD_SECONDS) return;

    const chunk = this.queue[0];
    try {
      sb.appendBuffer(chunk as unknown as BufferSource);
      this.queue.shift();
      this.queueBytes -= chunk.byteLength;
      this.bufferedBytes += chunk.byteLength;
      this.appending = true;
      this.quotaBlocked = false;
    } catch (err) {
      if (err instanceof DOMException && err.name === "QuotaExceededError") {
        // 配额不足：先回收播放点之前的数据；若实在无数据可回收（例如刚起播或自动播放被拦），
        // 标记 quotaBlocked 并调低水位，等播放推进后由 timeupdate 再次驱动 pump 重试。
        this.shrinkBudget();
        const cutoff = ct - AGGRESSIVE_KEEP_BEHIND_SECONDS;
        if (cutoff > win.start + 0.5 && this.evictBefore(cutoff)) {
          this.appending = true;
          return;
        }
        this.quotaBlocked = true;
        return;
      }
      this.fail(err instanceof Error ? `追加实时混流数据失败：${err.message}` : "追加实时混流数据失败");
    }
  }

  /** 丢弃 `cutoff` 之前的已缓冲数据，并按时间占比扣减估算的缓冲字节数。 */
  private evictBefore(cutoff: number): boolean {
    const sb = this.sourceBuffer;
    if (!sb) return false;
    try {
      const b = sb.buffered;
      if (b.length === 0) return false;
      const start = b.start(0);
      const end = Math.min(cutoff, b.end(b.length - 1));
      if (end - start < 0.5) return false;
      let total = 0;
      let freed = 0;
      for (let i = 0; i < b.length; i++) {
        const s = b.start(i);
        const e = b.end(i);
        total += e - s;
        if (e <= end) freed += e - s;
        else if (s < end) freed += end - s;
      }
      sb.remove(start, end);
      if (total > 0) this.bufferedBytes = Math.max(0, this.bufferedBytes * (1 - Math.min(1, freed / total)));
      return true;
    } catch {
      return false;
    }
  }

  /** 遇到配额错误后下调水位：向前缓存秒数与缓冲字节上限都收缩到当前占用的安全比例。 */
  private shrinkBudget() {
    const win = this.bufferedWindow();
    const ct = Number.isFinite(this.video.currentTime) ? this.video.currentTime : 0;
    const ahead = Math.max(0, win.end - ct);
    if (ahead > 0) {
      this.maxAheadSeconds = Math.max(4, Math.min(this.maxAheadSeconds, Math.floor(ahead * 0.6)));
    }
    if (this.bufferedBytes > 0) {
      const hard = Math.max(16 * 1024 * 1024, Math.floor(this.bufferedBytes * 0.65));
      this.hardBufferBytes = Math.min(this.hardBufferBytes, hard);
      this.softBufferBytes = Math.min(this.softBufferBytes, Math.floor(this.hardBufferBytes * 0.75));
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

  /** 停止拉取、解绑播放事件并释放 MediaSource 对象地址（调用方随后会切换或清空 `<video>` 的 src）。 */
  stop() {
    this.stopped = true;
    try {
      this.abortCtrl?.abort();
    } catch {
      /* ignore */
    }
    this.abortCtrl = null;
    if (this.onMediaEvent) {
      for (const ev of ["timeupdate", "seeking", "seeked", "play", "playing", "progress"] as const) {
        this.video.removeEventListener(ev, this.onMediaEvent);
      }
      this.onMediaEvent = null;
    }
    this.sourceBuffer = null;
    this.source = null;
    this.queue = [];
    this.queueBytes = 0;
    this.bufferedBytes = 0;
    this.appending = false;
    this.networkDone = false;
    this.streamEnded = false;
    this.failed = false;
    this.quotaBlocked = false;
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