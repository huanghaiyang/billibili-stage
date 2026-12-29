import * as THREE from "three";
import type { StageQuality } from "../types";
import { clamp } from "./common";

export interface StageScene {
  /** 每帧逻辑更新。 */
  update(dt: number, elapsed: number, pointer: THREE.Vector2): void;
  /** 使用自己的 EffectComposer 渲染一帧。 */
  render(dt: number, elapsed: number): void;
  resize(width: number, height: number, pixelRatio: number): void;
  setQuality(quality: StageQuality, bloomEnabled: boolean, particleScale: number, glowEnabled: boolean): void;
  activate?(): void;
  deactivate?(): void;
  onPointerMove?(nx: number, ny: number, px: number, py: number): void;
  onPointerDown?(nx: number, ny: number, px: number, py: number, button: number): void;
  onPointerUp?(nx: number, ny: number, px: number, py: number, button: number): void;
  onWheel?(deltaY: number): void;
}

export interface EngineOptions {
  onAutoQuality?: (scale: number) => void;
}

/** 共享的 WebGL2 渲染引擎：管理画布尺寸、像素比、帧循环、自适应分辨率与输入分发。 */
export class StageEngine {
  readonly renderer: THREE.WebGLRenderer;
  readonly canvas: HTMLCanvasElement;
  private width = 1;
  private height = 1;
  private quality: StageQuality = "balanced";
  /** 舞台炫光：关闭后停用 Bloom 后处理与银幕 / 小电视背后的光晕（与画质档位独立）。 */
  private glow = true;
  private pixelScale = 1.0;
  private active: StageScene | null = null;
  private raf = 0;
  private lastTs = 0;
  private elapsed = 0;
  private pointerN = new THREE.Vector2(0, 0);
  private pointerSmooth = new THREE.Vector2(0, 0);
  private pointerPx = { x: 0, y: 0 };
  private dragging = false;
  private paused = false;
  private frameAccum = 0;
  private frameCount = 0;
  private cooldown = 0;
  private disposed = false;
  readonly options: EngineOptions;

  constructor(canvas: HTMLCanvasElement, options: EngineOptions = {}) {
    this.canvas = canvas;
    this.options = options;
    const renderer = new THREE.WebGLRenderer({
      canvas,
      antialias: false,
      alpha: false,
      stencil: false,
      depth: true,
      powerPreference: "high-performance",
      preserveDrawingBuffer: false,
    });
    renderer.outputColorSpace = THREE.SRGBColorSpace;
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.04;
    renderer.setClearColor(0x05060f, 1);
    this.renderer = renderer;
    renderer.debug.checkShaderErrors = true;

    canvas.addEventListener("pointermove", this.handlePointerMove, { passive: true });
    canvas.addEventListener("pointerdown", this.handlePointerDown);
    canvas.addEventListener("pointerup", this.handlePointerUp);
    canvas.addEventListener("pointercancel", this.handlePointerUp);
    canvas.addEventListener("pointerleave", this.handlePointerLeave);
    canvas.addEventListener("wheel", this.handleWheel, { passive: false });
    canvas.addEventListener("contextmenu", (e) => e.preventDefault());
    canvas.addEventListener("webglcontextlost", (e) => {
      e.preventDefault();
      console.warn("[BiliStage] WebGL 上下文丢失");
    });
  }

  setActive(scene: StageScene | null) {
    if (this.active === scene) return;
    this.active?.deactivate?.();
    this.active = scene;
    this.dragging = false;
    scene?.activate?.();
    if (scene) {
      const pr = this.pixelRatio();
      scene.setQuality(this.quality, this.quality !== "low", this.particleScale(), this.glow);
      scene.resize(this.width, this.height, pr);
    }
  }

  getActive(): StageScene | null {
    return this.active;
  }

  getQuality(): StageQuality {
    return this.quality;
  }

  getSize(): { width: number; height: number } {
    return { width: this.width, height: this.height };
  }

  particleScale(): number {
    return this.quality === "high" ? 1.35 : this.quality === "low" ? 0.55 : 1.0;
  }

  setQuality(q: StageQuality) {
    if (this.quality === q) return;
    this.quality = q;
    this.pixelScale = 1.0;
    this.active?.setQuality(this.quality, this.quality !== "low", this.particleScale(), this.glow);
    this.applyResolution();
  }

  /** 开关舞台炫光：即时作用于当前场景（探索页 / 放映厅），不改变画质档位与像素比。 */
  setGlow(enabled: boolean) {
    if (this.glow === enabled) return;
    this.glow = enabled;
    this.active?.setQuality(this.quality, this.quality !== "low", this.particleScale(), this.glow);
  }

  getGlow(): boolean {
    return this.glow;
  }

  private pixelRatio(): number {
    const dpr = window.devicePixelRatio || 1;
    const cap = this.quality === "high" ? 1.9 : this.quality === "balanced" ? 1.4 : 1.0;
    const base = Math.min(dpr, cap);
    return clamp(base * this.pixelScale, 0.62, 2.0);
  }

  resize() {
    const parent = this.canvas.parentElement;
    const w = Math.max(1, parent ? parent.clientWidth : window.innerWidth);
    const h = Math.max(1, parent ? parent.clientHeight : window.innerHeight);
    if (w === this.width && h === this.height && this.canvas.width > 0) {
      // 尺寸没变也要应用可能的像素比变化
      this.applyResolution();
      return;
    }
    this.width = w;
    this.height = h;
    this.applyResolution();
  }

  private applyResolution() {
    const pr = this.pixelRatio();
    this.renderer.setPixelRatio(pr);
    this.renderer.setSize(this.width, this.height, false);
    this.active?.resize(this.width, this.height, pr);
  }

  setPaused(paused: boolean) {
    this.paused = paused;
    if (!paused) this.lastTs = performance.now();
  }

  isPaused(): boolean {
    return this.paused;
  }

  start() {
    if (this.raf) return;
    this.lastTs = performance.now();
    const tick = (ts: number) => {
      if (this.disposed) return;
      this.raf = requestAnimationFrame(tick);
      let raw = (ts - this.lastTs) / 1000;
      this.lastTs = ts;
      if (raw <= 0 || raw > 0.5) raw = 0.016;
      if (this.paused || document.hidden || !this.active) return;
      const dt = Math.min(0.05, raw);
      this.elapsed += dt;
      this.pointerSmooth.lerp(this.pointerN, 1 - Math.exp(-6 * dt));
      this.active.update(dt, this.elapsed, this.pointerSmooth);
      this.active.render(dt, this.elapsed);
      this.autoScale(raw);
    };
    this.raf = requestAnimationFrame(tick);
  }

  /** 帧时间持续偏高时自动降低内部渲染分辨率（只降不升，避免来回抖动）。 */
  private autoScale(rawDt: number) {
    if (this.quality === "low" || rawDt > 0.25) return;
    this.frameAccum += rawDt;
    this.frameCount += 1;
    if (this.frameCount < 100) return;
    const avg = this.frameAccum / this.frameCount;
    this.frameAccum = 0;
    this.frameCount = 0;
    if (this.cooldown > 0) {
      this.cooldown -= 1;
      return;
    }
    if (avg > 0.03 && this.pixelScale > 0.74) {
      this.pixelScale = Math.max(0.72, this.pixelScale - 0.14);
      this.cooldown = 1;
      this.applyResolution();
      this.options.onAutoQuality?.(this.pixelScale);
    }
  }

  dispose() {
    this.disposed = true;
    cancelAnimationFrame(this.raf);
    this.canvas.removeEventListener("pointermove", this.handlePointerMove);
    this.canvas.removeEventListener("pointerdown", this.handlePointerDown);
    this.canvas.removeEventListener("pointerup", this.handlePointerUp);
    this.canvas.removeEventListener("pointercancel", this.handlePointerUp);
    this.canvas.removeEventListener("pointerleave", this.handlePointerLeave);
    this.canvas.removeEventListener("wheel", this.handleWheel);
    this.renderer.dispose();
  }

  private norm(e: PointerEvent): { nx: number; ny: number; px: number; py: number } {
    const rect = this.canvas.getBoundingClientRect();
    const px = e.clientX - rect.left;
    const py = e.clientY - rect.top;
    const nx = (px / Math.max(1, rect.width)) * 2 - 1;
    const ny = -((py / Math.max(1, rect.height)) * 2 - 1);
    return { nx, ny, px, py };
  }

  private handlePointerMove = (e: PointerEvent) => {
    const { nx, ny, px, py } = this.norm(e);
    this.pointerN.set(nx, ny);
    this.pointerPx = { x: px, y: py };
    this.active?.onPointerMove?.(nx, ny, px, py);
  };

  private handlePointerDown = (e: PointerEvent) => {
    const { nx, ny, px, py } = this.norm(e);
    this.dragging = true;
    this.pointerN.set(nx, ny);
    try {
      this.canvas.setPointerCapture(e.pointerId);
    } catch {
      /* ignore */
    }
    this.active?.onPointerDown?.(nx, ny, px, py, e.button);
  };

  private handlePointerUp = (e: PointerEvent) => {
    if (!this.dragging) return;
    this.dragging = false;
    const { nx, ny, px, py } = this.norm(e);
    try {
      this.canvas.releasePointerCapture(e.pointerId);
    } catch {
      /* ignore */
    }
    this.active?.onPointerUp?.(nx, ny, px, py, e.button);
  };

  private handlePointerLeave = () => {
    this.pointerN.set(0, 0);
  };

  private handleWheel = (e: WheelEvent) => {
    e.preventDefault();
    this.active?.onWheel?.(e.deltaY);
  };
}