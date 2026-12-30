import * as THREE from "three";
import { EffectComposer } from "three/examples/jsm/postprocessing/EffectComposer.js";
import { RenderPass } from "three/examples/jsm/postprocessing/RenderPass.js";
import { UnrealBloomPass } from "three/examples/jsm/postprocessing/UnrealBloomPass.js";
import { ShaderPass } from "three/examples/jsm/postprocessing/ShaderPass.js";
import { OutputPass } from "three/examples/jsm/postprocessing/OutputPass.js";
import { imgUrl } from "../api";
import { MseLivePlayer, isLiveMseSupported } from "../mse";
import type { LiveStreamInfo, PlaybackState, PlayInfo, StageQuality, VideoCard, VideoDetail } from "../types";
import type { StageScene } from "./engine";
import { GradeShader, NOISE_GLSL, clamp, damp, disposeObject, makeGlowMaterial } from "./common";

const SCREEN_W = 10.4;
const SCREEN_H = 5.85;
const SCREEN_Y = 0.55;
const SCREEN_ASPECT = SCREEN_W / SCREEN_H;
const CURVE_DEPTH = 1.35;
const FLOOR_Y = -3.25;
const CAM_BASE = new THREE.Vector3(0, 0.5, 9.9);
const CAM_TARGET = new THREE.Vector3(0, 0.38, 0);

export interface CinemaInfo {
  video: VideoCard;
  playInfo: PlayInfo;
  detail?: VideoDetail | null;
  resume: number;
  autoplay: boolean;
}

export interface CinemaCallbacks {
  onPlayback: (state: PlaybackState) => void;
  onError?: (message: string) => void;
  onAutoplayBlocked?: () => void;
}

const SCREEN_VERT = /* glsl */ `
  uniform float uCurve;
  varying vec2 vUv;
  varying float vCurveX;
  void main() {
    vUv = uv;
    vec3 p = position;
    float nx = position.x / ${(SCREEN_W / 2).toFixed(2)};
    float bend = nx * nx * uCurve;
    p.z += bend * ${CURVE_DEPTH.toFixed(3)};
    p.y += bend * 0.12;
    vCurveX = nx;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(p, 1.0);
  }
`;

const SCREEN_FRAG = /* glsl */ `
  precision highp float;
  uniform sampler2D tVideo;
  uniform sampler2D tPoster;
  uniform float uHasVideo;
  uniform float uHasPoster;
  uniform float uTime;
  uniform float uPlaying;
  uniform float uVideoAspect;
  uniform float uPosterAspect;
  uniform float uDim;
  uniform float uError;
  uniform vec3 uAccentA;
  uniform vec3 uAccentB;
  varying vec2 vUv;
  ${NOISE_GLSL}

  const float SA = ${SCREEN_ASPECT.toFixed(4)};

  float sdRoundBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
  }

  vec2 coverUv(vec2 uv, float videoAspect) {
    vec2 suv = uv;
    float va = max(videoAspect, 0.4);
    if (va < SA - 0.006) {
      suv.y = 0.5 + (uv.y - 0.5) * (va / SA);
    } else if (va > SA + 0.006) {
      suv.x = 0.5 + (uv.x - 0.5) * (SA / va);
    }
    return suv;
  }

  void main() {
    vec2 p = (vUv - 0.5) * vec2(SA, 1.0);
    float d = sdRoundBox(p, vec2(SA * 0.5, 0.5), 0.048);
    float shape = smoothstep(0.006, -0.006, d);
    if (shape < 0.002) discard;

    vec3 col;
    if (uHasVideo > 0.5) {
      vec2 suv = coverUv(vUv, uVideoAspect);
      // 视频帧由 <video> 以 sRGB 编码上传；关闭纹理的自动解码后在此手动转到线性空间，
      // 交给 OutputPass 统一做线性→sRGB，避免二次伽马导致画面发白。
      col = texture2D(tVideo, suv).rgb;
      col = pow(max(col, vec3(0.0)), vec3(2.2));
    } else if (uHasPoster > 0.5) {
      // Ken Burns 缓慢推近海报
      float zoom = 1.04 + 0.03 * sin(uTime * 0.18);
      vec2 suv = coverUv(0.5 + (vUv - 0.5) / zoom, uPosterAspect);
      col = texture2D(tPoster, suv).rgb * 0.72;
      col += mix(uAccentA, uAccentB, vUv.x) * 0.05;
    } else {
      vec2 np = vUv * vec2(2.6, 1.6);
      float g = fbm(np + vec2(uTime * 0.04, 0.0));
      float g2 = fbm(np * 2.2 - vec2(0.0, uTime * 0.03) + 3.7);
      col = mix(vec3(0.03, 0.04, 0.11), uAccentA * 0.35, smoothstep(0.3, 0.85, g + vUv.y * 0.2));
      col = mix(col, uAccentB * 0.28, smoothstep(0.45, 0.95, g2 + (1.0 - vUv.x) * 0.25) * 0.6);
    }

    // 屏幕亮度 + 轻微呼吸光
    col *= uDim;
    // 银幕边缘轻微暗角
    float edgeVig = smoothstep(0.42, 0.78, length(p * vec2(0.92, 1.0)));
    col *= mix(1.0, 0.80, edgeVig);

    // 圆角霓虹描边（粉→青渐变）
    vec3 borderCol = mix(uAccentA, uAccentB, clamp(vUv.x + 0.14 * sin(uTime * 0.45), 0.0, 1.0));
    float borderMask = smoothstep(-0.023, -0.004, d) * (1.0 - smoothstep(-0.004, 0.0, d));
    col = mix(col, borderCol, clamp(borderMask * 0.55, 0.0, 0.8));
    col += borderCol * borderMask * (1.1 + 0.65 * uPlaying + 0.12 * sin(uTime * 2.0));

    // 极细内框高光
    float inner = smoothstep(-0.034, -0.028, d) * (1.0 - smoothstep(-0.024, -0.018, d));
    col += vec3(0.75, 0.86, 1.0) * inner * 0.12;

    // 错误时压暗并降饱和
    if (uError > 0.5) {
      float l = dot(col, vec3(0.2126, 0.7152, 0.0722));
      col = mix(vec3(l), col, 0.35) * 0.55;
    }

    gl_FragColor = vec4(col, shape);
  }
`;

const FLOOR_VERT = /* glsl */ `
  varying vec3 vWorld;
  void main() {
    vec4 wp = modelMatrix * vec4(position, 1.0);
    vWorld = wp.xyz;
    gl_Position = projectionMatrix * viewMatrix * wp;
  }
`;

const FLOOR_FRAG = /* glsl */ `
  precision highp float;
  uniform float uTime;
  uniform float uGlow;
  uniform vec3 uAccentA;
  uniform vec3 uAccentB;
  varying vec3 vWorld;
  ${NOISE_GLSL}
  void main() {
    vec2 p = vWorld.xz;
    vec3 col = vec3(0.010, 0.013, 0.034);
    vec3 glowCol = mix(uAccentA, uAccentB, smoothstep(-6.5, 6.5, p.x));

    // 银幕下方地面漫射光
    vec2 q = vec2(p.x / 6.8, (p.y - 1.6) / 6.4);
    float g = exp(-dot(q, q) * 1.55);
    float shimmer = 0.78 + 0.22 * sin(p.x * 0.85 + uTime * 0.65) * cos(p.y * 0.7 - uTime * 0.45);
    col += glowCol * g * (0.16 + 0.30 * uGlow) * shimmer;

    // 银幕画面的垂直倒影色带
    float streak = exp(-pow(p.x / 4.8, 2.0)) * smoothstep(-5.0, 2.0, p.y) * smoothstep(19.0, 3.0, p.y);
    float ripple = 0.65 + 0.35 * sin(p.y * 1.35 - uTime * 0.85 + p.x * 0.55 + fbm(vec2(p.x * 0.4, p.y * 0.3 + uTime * 0.1)) * 2.0);
    col += glowCol * streak * ripple * 0.10 * (0.55 + 0.45 * uGlow);

    // 透视网格
    float gx = abs(fract(p.x * 0.5) - 0.5);
    float gz = abs(fract(p.y * 0.5) - 0.5);
    float w = 0.014 + 0.007 * smoothstep(-10.0, 12.0, p.y);
    float lx = 1.0 - smoothstep(0.0, w, gx);
    float lz = 1.0 - smoothstep(0.0, w, gz);
    float gridFade = smoothstep(-17.0, -3.0, p.y) * smoothstep(21.0, 7.0, p.y);
    vec3 gridCol = mix(uAccentB, glowCol, 0.5) * (0.14 + 0.24 * g);
    col += gridCol * max(lx, lz) * gridFade * (0.55 + 0.45 * uGlow);

    // 远处融入黑暗
    float far = smoothstep(-26.0, -7.0, p.y);
    col *= 0.25 + 0.75 * far;
    gl_FragColor = vec4(col, 1.0);
  }
`;

const BEAM_VERT = /* glsl */ `
  varying vec2 vUv;
  void main() {
    vUv = uv;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  }
`;

const BEAM_FRAG = /* glsl */ `
  precision highp float;
  uniform float uTime;
  uniform float uIntensity;
  uniform vec3 uColorA;
  uniform vec3 uColorB;
  varying vec2 vUv;
  ${NOISE_GLSL}
  void main() {
    float fade = smoothstep(0.0, 0.35, vUv.y) * smoothstep(1.0, 0.7, vUv.y);
    float n = fbm(vec2(vUv.x * 3.2 + 1.3, vUv.y * 2.4 - uTime * 0.07));
    float streak = 0.62 + 0.38 * sin(vUv.x * 26.0 + uTime * 0.5 + sin(vUv.y * 8.0 - uTime * 0.35) * 1.5);
    vec3 col = mix(uColorA, uColorB, vUv.x);
    float alpha = fade * (0.18 + 0.5 * n) * streak * uIntensity;
    gl_FragColor = vec4(col, alpha);
  }
`;

const DOME_VERT = /* glsl */ `
  varying vec3 vDir;
  void main() {
    vDir = position;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  }
`;

const DOME_FRAG = /* glsl */ `
  precision highp float;
  uniform float uTime;
  uniform vec3 uAccentA;
  uniform vec3 uAccentB;
  varying vec3 vDir;
  ${NOISE_GLSL}
  void main() {
    vec3 d = normalize(vDir);
    vec2 p = d.xy / (abs(d.z) + 0.65) * 1.3;
    float n1 = fbm(p * 1.2 + vec2(uTime * 0.01, 0.0) + 2.3);
    float n2 = fbm(p * 2.3 + vec2(0.0, -uTime * 0.008) + 5.1);
    vec3 col = mix(vec3(0.012, 0.016, 0.045), vec3(0.032, 0.036, 0.11), smoothstep(-0.8, 0.8, d.y));
    col = mix(col, vec3(0.09, 0.05, 0.19), smoothstep(0.35, 0.85, n1 + n2 * 0.2) * 0.55);
    float glowA = pow(max(0.0, dot(d, normalize(vec3(-0.5, 0.35, -0.78)))), 3.2);
    col += uAccentA * glowA * (0.12 + 0.38 * n2);
    float glowB = pow(max(0.0, dot(d, normalize(vec3(0.55, 0.2, -0.8)))), 3.2);
    col += uAccentB * glowB * (0.10 + 0.30 * n1);
    vec2 sp = floor(p * 150.0);
    float star = step(0.9965, hash21(sp)) * (0.5 + 0.5 * sin(uTime * 1.2 + hash21(sp + 3.7) * 20.0));
    col += vec3(0.85, 0.9, 1.0) * star * 0.65;
    gl_FragColor = vec4(col, 1.0);
  }
`;

const DUST_VERT = /* glsl */ `
  attribute float aSize;
  attribute float aPhase;
  attribute vec3 aColor;
  uniform float uTime;
  uniform float uPixelRatio;
  varying vec3 vColor;
  varying float vAlpha;
  void main() {
    vec3 p = position;
    p.x += sin(uTime * 0.18 + aPhase * 23.0) * 0.5;
    p.y += sin(uTime * 0.26 + aPhase * 17.0) * 0.35;
    p.z += cos(uTime * 0.15 + aPhase * 13.0) * 0.4;
    vec4 mv = modelViewMatrix * vec4(p, 1.0);
    vColor = aColor;
    vAlpha = 0.32 + 0.38 * sin(uTime * 0.8 + aPhase * 9.0);
    gl_PointSize = aSize * uPixelRatio * (66.0 / max(2.0, -mv.z));
    gl_Position = projectionMatrix * mv;
  }
`;

const DUST_FRAG = /* glsl */ `
  precision highp float;
  uniform vec4 uScreenRect;
  uniform vec2 uResolution;
  varying vec3 vColor;
  varying float vAlpha;
  void main() {
    // 播放区保护：按像素裁掉落入银幕投影包围盒内的微尘，任何微尘光斑都不会盖到视频画面上
    vec2 ndc = gl_FragCoord.xy / max(uResolution, vec2(1.0)) * 2.0 - 1.0;
    if (ndc.x > uScreenRect.x && ndc.x < uScreenRect.z && ndc.y > uScreenRect.y && ndc.y < uScreenRect.w) discard;
    vec2 c = gl_PointCoord - 0.5;
    float a = smoothstep(0.5, 0.04, length(c));
    a = pow(a, 1.8) * vAlpha;
    gl_FragColor = vec4(vColor, a);
  }
`;

/** 微尘初始排布参数：固定在银幕投影范围之外的左 / 右 / 上 / 下四条安全边带，深度决定大小与视差。 */
interface DustSeed {
  band: 0 | 1 | 2 | 3;
  along: number;
  outward: number;
  z: number;
}

function makeStripTexture(draw: (ctx: CanvasRenderingContext2D, w: number, h: number) => void): THREE.CanvasTexture {
  const canvas = document.createElement("canvas");
  canvas.width = 64;
  canvas.height = 256;
  const ctx = canvas.getContext("2d")!;
  draw(ctx, canvas.width, canvas.height);
  const tex = new THREE.CanvasTexture(canvas);
  tex.colorSpace = THREE.SRGBColorSpace;
  return tex;
}

/** 3D 曲面放映厅：曲面银幕贴 VideoTexture + 地面反射网格 + 投影光柱 + 浮尘 + 辉光后处理，并负责 <video> 播放控制。 */
export class CinemaScene implements StageScene {
  readonly scene = new THREE.Scene();
  readonly camera: THREE.PerspectiveCamera;
  private composer!: EffectComposer;
  private bloomPass!: UnrealBloomPass;
  private gradePass!: ShaderPass;
  /** 银幕背后的大辉光平面（随「舞台炫光」开关隐藏）。 */
  private haloMesh!: THREE.Mesh;

  private screenMat!: THREE.ShaderMaterial;
  private floorMat!: THREE.ShaderMaterial;
  private domeMat!: THREE.ShaderMaterial;
  private haloMat!: THREE.ShaderMaterial;
  private beams: { mat: THREE.ShaderMaterial; base: number }[] = [];
  private strips: THREE.MeshBasicMaterial[] = [];
  private dustMat!: THREE.ShaderMaterial;
  private dustGeo!: THREE.BufferGeometry;
  private dustMax = 300;
  private dustSeeds: DustSeed[] = [];
  private dustAspect = 0;
  private envGroup = new THREE.Group();

  private curveCurrent = 1;
  private curveTarget = 1;

  private pointerNow = new THREE.Vector2(0, 0);
  private pixelRatio = 1;
  private active = false;
  private disposed = false;

  // ---- 视频播放状态 ----
  private video: HTMLVideoElement;
  private videoTexture: THREE.VideoTexture;
  private posterTex: THREE.Texture | null = null;
  private posterToken = 0;
  private info: CinemaInfo | null = null;
  private segments: string[] = [];
  private segmentDurations: number[] = [];
  private segIndex = 0;
  private segOffset = 0;
  private totalDuration = 0;
  private pendingSeek = 0;
  private loadSeq = 0;
  private playing = false;
  private buffering = false;
  private ended = false;
  private loading = false;
  private errorMsg = "";
  private wantPlay = false;
  private qualityLabel = "高清 720P";
  private lastVolume = 0.85;
  private videoAspect = 16 / 9;
  private posterAspect = 16 / 9;
  private listeners: [keyof HTMLMediaElementEventMap, EventListener][] = [];
  /** DASH 实时混流（MSE）播放器；当前是否由实时混流驱动 */
  private live: MseLivePlayer;
  private liveActive = false;

  constructor(
    private readonly renderer: THREE.WebGLRenderer,
    videoEl: HTMLVideoElement,
    private readonly callbacks: CinemaCallbacks,
  ) {
    this.video = videoEl;
    this.video.playsInline = true;
    this.video.preload = "auto";
    this.video.crossOrigin = "anonymous";
    this.live = new MseLivePlayer(this.video);
    this.videoTexture = new THREE.VideoTexture(this.video);
    this.videoTexture.colorSpace = THREE.NoColorSpace;
    this.videoTexture.minFilter = THREE.LinearFilter;
    this.videoTexture.magFilter = THREE.LinearFilter;
    this.videoTexture.generateMipmaps = false;
    this.videoTexture.wrapS = THREE.ClampToEdgeWrapping;
    this.videoTexture.wrapT = THREE.ClampToEdgeWrapping;

    this.camera = new THREE.PerspectiveCamera(46, 16 / 10, 0.1, 160);
    this.camera.position.copy(CAM_BASE);
    this.camera.lookAt(CAM_TARGET);
    this.scene.add(this.envGroup);
    this.buildScene();
    this.setupComposer(1, 1);
    this.bindVideoEvents();
  }

  // ------------------------------------------------------------------
  // 3D 场景
  // ------------------------------------------------------------------

  private buildScene() {
    // 穹顶
    this.domeMat = new THREE.ShaderMaterial({
      uniforms: {
        uTime: { value: 0 },
        uAccentA: { value: new THREE.Color(0xfb5c99) },
        uAccentB: { value: new THREE.Color(0x22d3ee) },
      },
      vertexShader: DOME_VERT,
      fragmentShader: DOME_FRAG,
      side: THREE.BackSide,
      depthWrite: false,
    });
    const dome = new THREE.Mesh(new THREE.SphereGeometry(75, 40, 28), this.domeMat);
    dome.renderOrder = -10;
    this.scene.add(dome);

    // 银幕
    this.screenMat = new THREE.ShaderMaterial({
      uniforms: {
        tVideo: { value: this.videoTexture },
        tPoster: { value: null },
        uHasVideo: { value: 0 },
        uHasPoster: { value: 0 },
        uTime: { value: 0 },
        uPlaying: { value: 0 },
        uVideoAspect: { value: 16 / 9 },
        uPosterAspect: { value: 16 / 9 },
        uDim: { value: 1.0 },
        uError: { value: 0 },
        uCurve: { value: 1.0 },
        uAccentA: { value: new THREE.Color(0xfb5c99) },
        uAccentB: { value: new THREE.Color(0x22d3ee) },
      },
      vertexShader: SCREEN_VERT,
      fragmentShader: SCREEN_FRAG,
      transparent: true,
      depthWrite: false,
      side: THREE.DoubleSide,
      toneMapped: true,
    });
    const screenGeo = new THREE.PlaneGeometry(SCREEN_W, SCREEN_H, 64, 32);
    const screen = new THREE.Mesh(screenGeo, this.screenMat);
    screen.position.set(0, SCREEN_Y, 0);
    // 银幕最后绘制：确保浮尘、投影光束等加法混合特效不会叠在播放区（视频画面）之上
    screen.renderOrder = 20;
    this.scene.add(screen);

    // 银幕背后的大辉光
    this.haloMat = makeGlowMaterial(0xfb5c99, 0x2ad4ff, 0.9, 2.15);
    const halo = new THREE.Mesh(new THREE.PlaneGeometry(15.5, 9.6), this.haloMat);
    halo.position.set(0, SCREEN_Y + 0.1, -0.9);
    halo.renderOrder = -2;
    this.haloMesh = halo;
    this.scene.add(halo);

    // 地面
    this.floorMat = new THREE.ShaderMaterial({
      uniforms: {
        uTime: { value: 0 },
        uGlow: { value: 0 },
        uAccentA: { value: new THREE.Color(0xfb5c99) },
        uAccentB: { value: new THREE.Color(0x22d3ee) },
      },
      vertexShader: FLOOR_VERT,
      fragmentShader: FLOOR_FRAG,
    });
    const floor = new THREE.Mesh(new THREE.PlaneGeometry(80, 52, 1, 1), this.floorMat);
    floor.rotation.x = -Math.PI / 2;
    floor.position.set(0, FLOOR_Y, -2);
    this.scene.add(floor);

    // 投影光束：放映机点位到底边两角（扇形）
    const beamMat = (intensity: number, a: number, b: number) =>
      new THREE.ShaderMaterial({
        uniforms: {
          uTime: { value: 0 },
          uIntensity: { value: intensity },
          uColorA: { value: new THREE.Color(a) },
          uColorB: { value: new THREE.Color(b) },
        },
        vertexShader: BEAM_VERT,
        fragmentShader: BEAM_FRAG,
        transparent: true,
        depthWrite: false,
        side: THREE.DoubleSide,
        blending: THREE.AdditiveBlending,
        toneMapped: false,
      });
    const addFan = (
      apex: [number, number, number],
      left: [number, number, number],
      right: [number, number, number],
      mat: THREE.ShaderMaterial,
      renderOrder: number,
    ) => {
      const geo = new THREE.BufferGeometry();
      const positions = new Float32Array([...apex, ...left, ...right]);
      const uvs = new Float32Array([0.5, 0, 0, 1, 1, 1]);
      geo.setAttribute("position", new THREE.BufferAttribute(positions, 3));
      geo.setAttribute("uv", new THREE.BufferAttribute(uvs, 2));
      geo.setIndex([0, 1, 2]);
      const mesh = new THREE.Mesh(geo, mat);
      mesh.renderOrder = renderOrder;
      mesh.frustumCulled = false;
      this.scene.add(mesh);
    };
    // 底部投影机光束
    const lowerMat = beamMat(0.52, 0x2ad4ff, 0xfb6a9e);
    this.beams.push({ mat: lowerMat, base: 0.52 });
    addFan([0, -3.9, 6.6], [-SCREEN_W / 2 - 0.1, SCREEN_Y - SCREEN_H / 2 + 0.08, CURVE_DEPTH], [SCREEN_W / 2 + 0.1, SCREEN_Y - SCREEN_H / 2 + 0.08, CURVE_DEPTH], lowerMat, 4);
    // 顶部笼罩光束
    const upperMat = beamMat(0.3, 0xfb6a9e, 0x9f7bff);
    this.beams.push({ mat: upperMat, base: 0.3 });
    addFan([0, 6.8, 2.2], [-SCREEN_W / 2 - 0.2, SCREEN_Y + SCREEN_H / 2 - 0.05, CURVE_DEPTH], [SCREEN_W / 2 + 0.2, SCREEN_Y + SCREEN_H / 2 - 0.05, CURVE_DEPTH], upperMat, 3);

    // 两侧霓虹立柱
    const stripTex = makeStripTexture((ctx, w, h) => {
      const g = ctx.createLinearGradient(0, 0, 0, h);
      g.addColorStop(0, "rgba(255,255,255,0)");
      g.addColorStop(0.22, "rgba(255,255,255,0.55)");
      g.addColorStop(0.5, "rgba(255,255,255,1)");
      g.addColorStop(0.78, "rgba(255,255,255,0.55)");
      g.addColorStop(1, "rgba(255,255,255,0)");
      ctx.fillStyle = g;
      ctx.fillRect(w * 0.32, 0, w * 0.36, h);
      const g2 = ctx.createLinearGradient(0, 0, 0, h);
      g2.addColorStop(0, "rgba(255,255,255,0)");
      g2.addColorStop(0.5, "rgba(255,255,255,0.25)");
      g2.addColorStop(1, "rgba(255,255,255,0)");
      ctx.fillStyle = g2;
      ctx.fillRect(w * 0.1, 0, w * 0.8, h);
    });
    for (const side of [-1, 1] as const) {
      const color = side < 0 ? 0xff5f9c : 0x2ad4ff;
      const mat = new THREE.MeshBasicMaterial({
        map: stripTex,
        color: new THREE.Color(color).multiplyScalar(1.8),
        transparent: true,
        opacity: 0.85,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
        toneMapped: false,
        side: THREE.DoubleSide,
      });
      const strip = new THREE.Mesh(new THREE.PlaneGeometry(0.6, 10.2), mat);
      strip.position.set(side * 7.35, 0.75, -2.6);
      strip.renderOrder = 3;
      this.scene.add(strip);
      this.strips.push(mat);

      // 立柱背后的柔光
      const soft = new THREE.Mesh(
        new THREE.PlaneGeometry(3.2, 11.0),
        makeGlowMaterial(color, color, 0.32, 1.6),
      );
      soft.position.set(side * 7.35, 0.75, -2.8);
      soft.renderOrder = 2;
      this.scene.add(soft);
    }

    // 地平线光条
    const horizonTex = makeStripTexture((ctx, w, h) => {
      const g = ctx.createLinearGradient(0, 0, w, 0);
      g.addColorStop(0, "rgba(255,255,255,0)");
      g.addColorStop(0.5, "rgba(255,255,255,1)");
      g.addColorStop(1, "rgba(255,255,255,0)");
      ctx.fillStyle = g;
      ctx.fillRect(0, h * 0.42, w, h * 0.16);
    });
    for (const [col, y, z, op] of [
      [0xfb5c99, -2.86, -2.4, 0.75],
      [0x2ad4ff, -2.95, -2.5, 0.5],
    ] as const) {
      const mat = new THREE.MeshBasicMaterial({
        map: horizonTex,
        color: new THREE.Color(col).multiplyScalar(1.4),
        transparent: true,
        opacity: op,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
        toneMapped: false,
      });
      const line = new THREE.Mesh(new THREE.PlaneGeometry(26, 0.07), mat);
      line.position.set(0, y, z);
      line.renderOrder = 1;
      this.scene.add(line);
    }

    // 漂浮微尘：只分布在银幕四周的安全边带（左右 / 上方 / 下方），不进入播放区
    const count = this.dustMax;
    const pos = new Float32Array(count * 3);
    const size = new Float32Array(count);
    const phase = new Float32Array(count);
    const color = new Float32Array(count * 3);
    const palette = [new THREE.Color(0xffffff), new THREE.Color(0xffb8d6), new THREE.Color(0x9fe8ff), new THREE.Color(0xd9c7ff)];
    this.dustSeeds = [];
    for (let i = 0; i < count; i++) {
      const r = Math.random();
      const band: DustSeed["band"] = r < 0.26 ? 0 : r < 0.52 ? 1 : r < 0.7 ? 2 : 3;
      this.dustSeeds.push({
        band,
        along: Math.random(),
        outward: Math.random(),
        z: -4.5 + Math.random() * 10.5,
      });
      size[i] = 0.45 + Math.random() * 1.15;
      phase[i] = Math.random();
      const c = palette[Math.floor(Math.random() * palette.length)];
      color[i * 3] = c.r;
      color[i * 3 + 1] = c.g;
      color[i * 3 + 2] = c.b;
    }
    const geo = new THREE.BufferGeometry();
    geo.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    geo.setAttribute("aSize", new THREE.BufferAttribute(size, 1));
    geo.setAttribute("aPhase", new THREE.BufferAttribute(phase, 1));
    geo.setAttribute("aColor", new THREE.BufferAttribute(color, 3));
    this.dustGeo = geo;
    this.dustMat = new THREE.ShaderMaterial({
      uniforms: {
        uTime: { value: 0 },
        uPixelRatio: { value: 1 },
        uScreenRect: { value: new THREE.Vector4(-0.88, -0.88, 0.88, 0.88) },
        uResolution: { value: new THREE.Vector2(1, 1) },
      },
      vertexShader: DUST_VERT,
      fragmentShader: DUST_FRAG,
      transparent: true,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
      toneMapped: false,
    });
    const dust = new THREE.Points(geo, this.dustMat);
    dust.frustumCulled = false;
    dust.renderOrder = 8;
    this.scene.add(dust);
    this.layoutDust(this.camera.aspect);
  }

  /** 按当前画幅把微尘排布在银幕 NDC 投影包围盒之外（左右 / 上方 / 下方安全边带），并保持各自深度。 */
  private layoutDust(aspect: number) {
    if (!this.dustGeo || !this.dustSeeds.length) return;
    const cam = new THREE.PerspectiveCamera(46, Math.max(0.4, aspect), 0.1, 160);
    cam.position.copy(CAM_BASE);
    cam.lookAt(CAM_TARGET);
    cam.updateProjectionMatrix();
    cam.updateMatrixWorld();
    // 全弯曲面银幕的投影包围盒（平面模式范围更小，因此对两种模式都安全）
    let sx0 = Infinity;
    let sx1 = -Infinity;
    let sy0 = Infinity;
    let sy1 = -Infinity;
    const p = new THREE.Vector3();
    for (let i = 0; i <= 12; i++) {
      const nx = -1 + i / 6;
      const bend = nx * nx;
      const x = nx * (SCREEN_W / 2);
      const z = bend * CURVE_DEPTH;
      for (const sideY of [-1, 1] as const) {
        const y = SCREEN_Y + sideY * (SCREEN_H / 2) + bend * 0.12;
        p.set(x, y, z).project(cam);
        sx0 = Math.min(sx0, p.x);
        sx1 = Math.max(sx1, p.x);
        sy0 = Math.min(sy0, p.y);
        sy1 = Math.max(sy1, p.y);
      }
    }
    const gap = 0.045;
    const edgeX = 1.08;
    const edgeY = 1.1;
    const attr = this.dustGeo.getAttribute("position") as THREE.BufferAttribute;
    const arr = attr.array as Float32Array;
    const dir = new THREE.Vector3();
    const origin = cam.position;
    for (let i = 0; i < this.dustSeeds.length; i++) {
      const s = this.dustSeeds[i];
      let ndcX = 0;
      let ndcY = 0;
      if (s.band === 0 || s.band === 1) {
        const extent = s.band === 0 ? -sx0 : sx1;
        const sign = s.band === 0 ? -1 : 1;
        ndcX = sign * (extent + gap + s.outward * Math.max(0.03, edgeX - extent - gap));
        ndcY = -1.04 + s.along * 2.08;
      } else if (s.band === 2) {
        ndcY = sy1 + gap + s.outward * Math.max(0.03, edgeY - sy1 - gap);
        ndcX = -0.94 + s.along * 1.88;
      } else {
        ndcY = sy0 - gap - s.outward * Math.max(0.03, sy0 + edgeY - gap);
        ndcX = -0.94 + s.along * 1.88;
      }
      dir.set(ndcX, ndcY, 0.5).unproject(cam).sub(origin).normalize();
      const t = (s.z - origin.z) / dir.z;
      arr[i * 3] = origin.x + dir.x * t;
      arr[i * 3 + 1] = origin.y + dir.y * t;
      arr[i * 3 + 2] = s.z;
    }
    attr.needsUpdate = true;
    this.dustAspect = aspect;
  }

  /** 计算银幕在当前相机与曲率下的 NDC 投影包围盒（含少量安全边距），用于裁掉落入播放区的微尘像素。 */
  private updateScreenMask() {
    if (!this.dustMat) return;
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    const v = new THREE.Vector3();
    const curve = this.curveCurrent;
    for (let i = 0; i <= 8; i++) {
      const nx = -1 + i / 4;
      const x = nx * (SCREEN_W / 2);
      const bend = nx * nx * curve;
      const z = bend * CURVE_DEPTH;
      for (const sy of [-1, 1] as const) {
        const y = SCREEN_Y + sy * (SCREEN_H / 2) + bend * 0.12;
        v.set(x, y, z).project(this.camera);
        minX = Math.min(minX, v.x);
        maxX = Math.max(maxX, v.x);
        minY = Math.min(minY, v.y);
        maxY = Math.max(maxY, v.y);
      }
    }
    const pad = 0.02;
    (this.dustMat.uniforms.uScreenRect.value as THREE.Vector4).set(minX - pad, minY - pad, maxX + pad, maxY + pad);
  }

  private setupComposer(width: number, height: number) {
    this.composer = new EffectComposer(this.renderer);
    this.composer.addPass(new RenderPass(this.scene, this.camera));
    this.bloomPass = new UnrealBloomPass(new THREE.Vector2(width, height), 0.4, 0.6, 0.74);
    this.composer.addPass(this.bloomPass);
    this.gradePass = new ShaderPass(GradeShader);
    this.gradePass.uniforms.uVignette.value = 0.72;
    this.gradePass.uniforms.uGrain.value = 0.02;
    this.gradePass.uniforms.uAberration.value = 0.0016;
    this.gradePass.uniforms.uSaturation.value = 1.04;
    this.composer.addPass(this.gradePass);
    this.composer.addPass(new OutputPass());
  }

  // ------------------------------------------------------------------
  // 视频事件
  // ------------------------------------------------------------------

  private bindVideoEvents() {
    const on = (name: keyof HTMLMediaElementEventMap, fn: EventListener) => {
      this.video.addEventListener(name, fn);
      this.listeners.push([name, fn]);
    };
    on("loadedmetadata", () => {
      const v = this.video;
      if (!this.info) return;
      const d = Number.isFinite(v.duration) && v.duration > 0 ? v.duration : 0;
      if (this.segments.length <= 1) {
        if (d > 0) {
          this.totalDuration = d;
          this.segmentDurations = [d];
        }
      } else if (d > 0 && this.segIndex < this.segmentDurations.length) {
        this.segmentDurations[this.segIndex] = d;
      }
      const vw = v.videoWidth || 16;
      const vh = v.videoHeight || 9;
      if (vw > 0 && vh > 0) {
        this.videoAspect = vw / vh;
        this.screenMat.uniforms.uVideoAspect.value = this.videoAspect;
      }
      if (this.pendingSeek > 0.25) {
        const target = clamp(this.pendingSeek, 0, Math.max(0, (d || this.totalDuration) - 0.25));
        this.pendingSeek = 0;
        if (target > 0.05) {
          try {
            v.currentTime = target;
          } catch {
            /* 某些容器尚未可寻址，忽略 */
          }
        }
      }
      this.emitState();
    });
    on("loadeddata", () => {
      if (!this.info) return;
      this.screenMat.uniforms.uHasVideo.value = 1;
      this.screenMat.uniforms.uDim.value = 1;
      this.loading = false;
      this.emitState();
    });
    on("canplay", () => {
      const wasBuffering = this.buffering;
      this.buffering = false;
      if (wasBuffering) this.emitState();
    });
    on("waiting", () => {
      if (!this.ended && this.info) this.buffering = true;
    });
    on("playing", () => {
      if (!this.info) return;
      const was = this.playing;
      this.playing = true;
      this.loading = false;
      this.buffering = false;
      this.ended = false;
      this.errorMsg = "";
      this.screenMat.uniforms.uError.value = 0;
      this.screenMat.uniforms.uHasVideo.value = 1;
      this.screenMat.uniforms.uDim.value = 1;
      if (!was) this.emitState();
    });
    on("pause", () => {
      if (!this.info) return;
      // 视频切段加载时 video 会触发 pause，此时不覆盖逻辑状态
      if (this.loading && !this.video.ended && this.video.readyState < 2) return;
      if (this.playing) {
        this.playing = false;
        this.emitState();
      }
    });
    on("ended", () => {
      if (!this.info) return;
      const next = this.segIndex + 1;
      if (next < this.segments.length) {
        const dur = this.segmentDurations[this.segIndex] || this.video.duration || 0;
        this.segOffset += Number.isFinite(dur) ? dur : 0;
        this.segIndex = next;
        this.pendingSeek = 0;
        this.wantPlay = true;
        this.loadSegment(next, true);
        return;
      }
      this.playing = false;
      this.ended = true;
      this.buffering = false;
      this.emitState();
    });
    on("error", () => {
      if (!this.info || !this.video.getAttribute("src")) return;
      const code = this.video.error?.code ?? 0;
      const map: Record<number, string> = {
        1: "视频加载被中止",
        2: "网络错误，视频流无法下载",
        3: "视频解码失败",
        4: "视频格式不受支持或地址已失效",
      };
      this.fail(map[code] || `视频播放失败（错误码 ${code}）`);
    });
    on("volumechange", () => {
      // 同步静音状态由 setVolume/toggleMute 维护，无需额外处理
    });
  }

  // ------------------------------------------------------------------
  // 加载与播放控制
  // ------------------------------------------------------------------

  load(info: CinemaInfo) {
    this.loadSeq += 1;
    const seq = this.loadSeq;
    void seq;
    // 停止上一首（含实时混流拉取）
    this.stopLive();
    this.wantPlay = false;
    this.playing = false;
    this.ended = false;
    this.buffering = false;
    this.loading = true;
    this.errorMsg = "";
    this.pendingSeek = 0;
    this.segIndex = 0;
    this.segOffset = 0;
    this.info = info;
    const liveInfo = info.playInfo.live;
    const useLive = !!(liveInfo && isLiveMseSupported(liveInfo.mime));
    this.segments = useLive ? [] : info.playInfo.urls.slice(0, 4);
    this.segmentDurations = useLive ? [] : info.playInfo.segments.slice(0, this.segments.length);
    this.totalDuration = info.playInfo.duration || info.video.duration || 0;
    this.qualityLabel = info.playInfo.quality_label || "高清 720P";
    this.wantPlay = info.autoplay;
    this.screenMat.uniforms.uHasVideo.value = 0;
    this.screenMat.uniforms.uError.value = 0;
    this.screenMat.uniforms.uDim.value = 0.78;
    this.videoAspect = 16 / 9;
    this.screenMat.uniforms.uVideoAspect.value = this.videoAspect;

    this.setPoster(info.video.pic);

    if (useLive && liveInfo) {
      // DASH 实时混流：MSE 边收边播，无需等待完整缓存
      let resume = Math.max(0, info.resume || 0);
      if (resume > 0 && this.totalDuration > 0 && resume >= this.totalDuration - 3) resume = 0;
      this.pendingSeek = resume;
      this.emitState();
      this.startLive(liveInfo, this.wantPlay);
      return;
    }

    if (this.segments.length === 0) {
      this.fail("没有可用的视频流地址");
      return;
    }

    let resume = Math.max(0, info.resume || 0);
    if (resume > 0 && this.totalDuration > 0 && resume >= this.totalDuration - 3) resume = 0;
    let startSeg = 0;
    let offset = 0;
    if (this.segmentDurations.length === this.segments.length && resume > 0.5) {
      while (startSeg < this.segments.length - 1 && resume >= offset + this.segmentDurations[startSeg] - 0.2) {
        offset += this.segmentDurations[startSeg];
        startSeg += 1;
      }
    }
    this.segIndex = startSeg;
    this.segOffset = offset;
    this.pendingSeek = resume - offset;
    this.emitState();
    this.loadSegment(startSeg, this.wantPlay);
  }

  /** 启动 DASH 实时混流（MSE）播放。 */
  private startLive(live: LiveStreamInfo, autoplay: boolean) {
    this.loading = true;
    this.buffering = true;
    this.screenMat.uniforms.uDim.value = 0.8;
    try {
      this.video.pause();
    } catch {
      /* ignore */
    }
    const seq = this.loadSeq;
    const started = this.live.start(live.url, live.mime, live.duration || this.totalDuration, {
      onError: (msg) => {
        if (seq !== this.loadSeq || !this.info) return;
        this.fail(msg);
      },
    });
    if (!started) {
      this.fail("当前播放器不支持该清晰度的实时混流编码");
      return;
    }
    this.liveActive = true;
    this.applyVolume();
    if (autoplay) this.tryAutoplay();
  }

  /** 停止实时混流拉取；`wasLive` 时同时卸下 MSE 的 blob src，避免释放对象地址触发误报错。 */
  private stopLive() {
    const wasLive = this.liveActive;
    this.liveActive = false;
    this.live.stop();
    if (wasLive) {
      try {
        this.video.pause();
      } catch {
        /* ignore */
      }
      if ((this.video.getAttribute("src") || "").startsWith("blob:")) {
        this.video.removeAttribute("src");
        this.video.load();
      }
    }
  }

  private tryAutoplay() {
    const p = this.video.play();
    if (p && typeof p.catch === "function") {
      p.catch((err: DOMException) => {
        if (err && err.name === "NotAllowedError") {
          this.loading = false;
          this.buffering = false;
          this.playing = false;
          this.emitState();
          this.callbacks.onAutoplayBlocked?.();
        }
        // AbortError 来自切源，忽略
      });
    }
  }

  private loadSegment(index: number, autoplay: boolean) {
    const url = this.segments[index];
    if (!url) {
      this.fail("视频分段地址缺失");
      return;
    }
    const v = this.video;
    this.loading = true;
    this.buffering = true;
    this.screenMat.uniforms.uDim.value = 0.8;
    try {
      v.pause();
    } catch {
      /* ignore */
    }
    v.src = url;
    v.load();
    this.applyVolume();
    if (autoplay) this.tryAutoplay();
  }

  private fail(message: string) {
    if (this.liveActive) {
      // 实时混流失败：先停掉拉取并卸下 blob src，避免后续 video error 重复触发回退
      this.liveActive = false;
      this.live.stop();
      try {
        this.video.pause();
      } catch {
        /* ignore */
      }
      this.video.removeAttribute("src");
      this.video.load();
    }
    this.loading = false;
    this.buffering = false;
    this.playing = false;
    this.ended = false;
    this.errorMsg = message;
    this.screenMat.uniforms.uError.value = 1;
    this.screenMat.uniforms.uDim.value = 0.6;
    this.emitState();
    this.callbacks.onError?.(message);
  }

  /** 在请求详情 / 播放地址阶段失败时，让银幕也进入暗场错误态。 */
  showExternalError(message: string) {
    if (this.errorMsg === message) return;
    this.loading = false;
    this.buffering = false;
    this.playing = false;
    this.ended = false;
    this.errorMsg = message;
    this.screenMat.uniforms.uError.value = 1;
    this.screenMat.uniforms.uDim.value = 0.6;
    this.emitState();
  }

  private applyVolume() {
    const v = this.video;
    v.volume = clamp(this.lastVolume, 0, 1);
  }

  private emitState() {
    if (!this.info) return;
    const state: PlaybackState = {
      bvid: this.info.video.bvid,
      video: this.info.video,
      playing: this.playing,
      time: this.getTime(),
      duration: this.getDuration(),
      quality: this.qualityLabel,
      error: this.errorMsg,
      ended: this.ended,
    };
    this.callbacks.onPlayback(state);
  }

  togglePlay() {
    const v = this.video;
    if (!this.info) return;
    if (this.errorMsg) return;
    if (this.ended) {
      this.ended = false;
      try {
        v.currentTime = 0;
      } catch {
        /* ignore */
      }
      this.play();
      return;
    }
    if (v.paused) this.play();
    else v.pause();
  }

  play() {
    if (!this.info || this.errorMsg) return;
    this.wantPlay = true;
    const p = this.video.play();
    if (p && typeof p.catch === "function") {
      p.catch((err: DOMException) => {
        if (err && err.name === "NotAllowedError") {
          this.playing = false;
          this.emitState();
          this.callbacks.onAutoplayBlocked?.();
        }
      });
    }
  }

  pause() {
    this.wantPlay = false;
    try {
      this.video.pause();
    } catch {
      /* ignore */
    }
    if (this.playing) {
      this.playing = false;
      this.emitState();
    }
  }

  seek(seconds: number) {
    if (!this.info || this.errorMsg) return;
    const total = this.getDuration();
    const abs = clamp(seconds, 0, Math.max(0, total - 0.08));
    if (this.ended) this.ended = false;
    const multi = this.segments.length > 1 && this.segmentDurations.length === this.segments.length;
    if (multi) {
      let idx = 0;
      let offset = 0;
      while (idx < this.segments.length - 1 && abs >= offset + this.segmentDurations[idx] - 0.05) {
        offset += this.segmentDurations[idx];
        idx += 1;
      }
      const local = clamp(abs - offset, 0, Math.max(0, this.segmentDurations[idx] - 0.05));
      if (idx !== this.segIndex) {
        const keep = this.wantPlay || !this.video.paused;
        this.segIndex = idx;
        this.segOffset = offset;
        this.pendingSeek = local;
        this.loadSegment(idx, keep);
      } else {
        try {
          this.video.currentTime = local;
        } catch {
          /* ignore */
        }
      }
    } else {
      try {
        this.video.currentTime = abs;
      } catch {
        /* ignore */
      }
    }
    this.emitState();
  }

  seekBy(delta: number) {
    this.seek(this.getTime() + delta);
  }

  retry() {
    if (!this.info) return;
    const resume = this.getTime();
    this.load({ ...this.info, resume, autoplay: true });
  }

  setVolume(v: number, persist = true) {
    const prev = this.lastVolume;
    this.lastVolume = clamp(v, 0, 1);
    this.video.volume = this.lastVolume;
    if (persist && this.lastVolume > 0) this.video.muted = false;
    // persist=true 表示由用户交互触发，需要把新状态回传给控制端
    if (persist && Math.abs(prev - this.lastVolume) > 0.0001) this.callbacks.onPlayback(this.snapshot());
  }

  toggleMute(): boolean {
    this.video.muted = !this.video.muted;
    if (!this.video.muted && this.video.volume <= 0.01) {
      this.video.volume = 0.5;
    }
    return this.video.muted;
  }

  setMuted(muted: boolean) {
    this.video.muted = muted;
  }

  isMuted(): boolean {
    return this.video.muted;
  }

  getVolume(): number {
    return this.video.volume;
  }

  getTime(): number {
    if (!this.info) return 0;
    if (this.ended) return this.getDuration();
    const t = Number.isFinite(this.video.currentTime) ? this.video.currentTime : 0;
    if (this.segments.length > 1 && this.segmentDurations.length === this.segments.length) {
      return clamp(this.segOffset + t, 0, Math.max(0, this.getDuration()));
    }
    return Math.max(0, t);
  }

  getDuration(): number {
    if (!this.info) return 0;
    if (this.segments.length > 1 && this.segmentDurations.length === this.segments.length) {
      const sum = this.segmentDurations.reduce((a, b) => a + b, 0);
      return sum > 0 ? sum : this.totalDuration;
    }
    const vd = Number.isFinite(this.video.duration) && this.video.duration > 0 ? this.video.duration : 0;
    return vd || this.totalDuration || 0;
  }

  isPlaying(): boolean {
    return this.playing;
  }

  isLoading(): boolean {
    return this.loading && !this.errorMsg;
  }

  isBuffering(): boolean {
    return this.buffering && !this.errorMsg && !this.loading;
  }

  isEnded(): boolean {
    return this.ended;
  }

  hasError(): boolean {
    return !!this.errorMsg;
  }

  getError(): string {
    return this.errorMsg;
  }

  getInfo(): CinemaInfo | null {
    return this.info;
  }

  getQualityLabel(): string {
    return this.qualityLabel;
  }

  setCurve(on: boolean) {
    this.curveTarget = on ? 1 : 0;
  }

  getCurveTarget(): boolean {
    return this.curveTarget > 0.5;
  }

  snapshot(): PlaybackState {
    return {
      bvid: this.info?.video.bvid ?? "",
      video: this.info?.video,
      playing: this.playing,
      time: this.getTime(),
      duration: this.getDuration(),
      quality: this.qualityLabel,
      error: this.errorMsg,
      ended: this.ended,
    };
  }

  setPoster(pic: string) {
    this.posterToken += 1;
    const token = this.posterToken;
    if (this.posterTex) {
      this.posterTex.dispose();
      this.posterTex = null;
    }
    this.screenMat.uniforms.tPoster.value = null;
    this.screenMat.uniforms.uHasPoster.value = 0;
    this.posterAspect = 16 / 9;
    if (!pic) return;
    const loader = new THREE.TextureLoader();
    loader.load(
      imgUrl(pic, 1280, 720),
      (tex) => {
        if (token !== this.posterToken) {
          tex.dispose();
          return;
        }
        tex.colorSpace = THREE.SRGBColorSpace;
        tex.anisotropy = Math.min(4, this.renderer.capabilities.getMaxAnisotropy());
        tex.minFilter = THREE.LinearFilter;
        tex.generateMipmaps = false;
        const img = tex.image as HTMLImageElement | undefined;
        if (img && img.naturalWidth && img.naturalHeight) {
          this.posterAspect = img.naturalWidth / img.naturalHeight;
        }
        this.posterTex = tex;
        this.screenMat.uniforms.tPoster.value = tex;
        this.screenMat.uniforms.uHasPoster.value = 1;
        this.screenMat.uniforms.uPosterAspect.value = this.posterAspect;
      },
      undefined,
      () => {
        /* 海报加载失败时使用程序化背景 */
      },
    );
  }

  clearMedia() {
    this.loadSeq += 1;
    this.stopLive();
    this.wantPlay = false;
    this.playing = false;
    this.ended = false;
    this.loading = false;
    this.buffering = false;
    this.errorMsg = "";
    this.info = null;
    this.segments = [];
    this.segmentDurations = [];
    this.totalDuration = 0;
    this.pendingSeek = 0;
    try {
      this.video.pause();
    } catch {
      /* ignore */
    }
    this.video.removeAttribute("src");
    this.video.load();
    this.screenMat.uniforms.uHasVideo.value = 0;
    this.screenMat.uniforms.uError.value = 0;
    this.screenMat.uniforms.uDim.value = 0.7;
    this.posterToken += 1;
    if (this.posterTex) {
      this.posterTex.dispose();
      this.posterTex = null;
    }
    this.screenMat.uniforms.tPoster.value = null;
    this.screenMat.uniforms.uHasPoster.value = 0;
  }

  // ------------------------------------------------------------------
  // StageScene 生命周期
  // ------------------------------------------------------------------

  resize(width: number, height: number, pixelRatio: number) {
    this.pixelRatio = pixelRatio;
    this.camera.aspect = width / Math.max(1, height);
    this.camera.updateProjectionMatrix();
    this.composer.setPixelRatio(pixelRatio);
    this.composer.setSize(width, height);
    this.bloomPass.resolution.set(width * pixelRatio * 0.5, height * pixelRatio * 0.5);
    if (this.dustMat) {
      this.dustMat.uniforms.uPixelRatio.value = pixelRatio;
      (this.dustMat.uniforms.uResolution.value as THREE.Vector2).set(width * pixelRatio, height * pixelRatio);
    }
    if (Math.abs(this.camera.aspect - this.dustAspect) > 0.005) this.layoutDust(this.camera.aspect);
  }

  setQuality(quality: StageQuality, bloomEnabled: boolean, particleScale: number, glowEnabled = true) {
    this.bloomPass.enabled = bloomEnabled && glowEnabled;
    this.haloMesh.visible = glowEnabled;
    this.bloomPass.strength = quality === "high" ? 0.48 : 0.38;
    this.bloomPass.radius = quality === "high" ? 0.68 : 0.58;
    this.bloomPass.threshold = quality === "high" ? 0.68 : 0.76;
    if (this.dustGeo) this.dustGeo.setDrawRange(0, Math.min(this.dustMax, Math.max(60, Math.floor(this.dustMax * particleScale))));
    this.gradePass.uniforms.uGrain.value = quality === "high" ? 0.016 : quality === "low" ? 0.01 : 0.02;
    this.gradePass.uniforms.uAberration.value = quality === "low" ? 0.0007 : 0.0016;
    this.gradePass.uniforms.uVignette.value = quality === "low" ? 0.5 : 0.72;
  }

  activate() {
    if (this.active) return;
    this.active = true;
    this.renderer.domElement.style.cursor = "default";
  }

  deactivate() {
    this.active = false;
    this.pause();
  }

  onPointerMove(_nx: number, _ny: number) {
    /* 相机视差直接使用共享的 pointer 向量 */
  }

  update(dt: number, elapsed: number, pointer: THREE.Vector2) {
    this.pointerNow.copy(pointer);
    // 相机缓慢视差
    const tx = pointer.x * 0.42;
    const ty = CAM_BASE.y + pointer.y * 0.16;
    this.camera.position.x = damp(this.camera.position.x, tx, 2.2, dt);
    this.camera.position.y = damp(this.camera.position.y, ty, 2.2, dt);
    this.camera.position.z = CAM_BASE.z;
    this.camera.lookAt(CAM_TARGET.x + pointer.x * 0.1, CAM_TARGET.y - pointer.y * 0.08, CAM_TARGET.z);

    // 曲面/平面平滑切换
    this.curveCurrent = damp(this.curveCurrent, this.curveTarget, 5.0, dt);
    this.screenMat.uniforms.uCurve.value = this.curveCurrent;
    this.camera.updateMatrixWorld();
    this.updateScreenMask();

    const playingSmooth = this.screenMat.uniforms.uPlaying.value as number;
    const targetPlay = this.playing ? 1 : 0.25;
    const ps = damp(playingSmooth, targetPlay, 3.5, dt);
    this.screenMat.uniforms.uPlaying.value = ps;
    this.screenMat.uniforms.uTime.value = elapsed;
    if (!this.errorMsg && !this.loading && this.screenMat.uniforms.uHasVideo.value > 0.5) {
      this.screenMat.uniforms.uDim.value = 1.0;
    }

    this.floorMat.uniforms.uTime.value = elapsed;
    this.floorMat.uniforms.uGlow.value = ps;
    this.domeMat.uniforms.uTime.value = elapsed;
    this.haloMat.uniforms.uTime.value = elapsed;
    this.dustMat.uniforms.uTime.value = elapsed;
    for (const b of this.beams) {
      b.mat.uniforms.uTime.value = elapsed;
      b.mat.uniforms.uIntensity.value = b.base * (0.6 + 0.4 * ps) * (0.9 + 0.1 * Math.sin(elapsed * 0.9));
    }
    this.strips.forEach((m, i) => {
      m.opacity = (0.68 + 0.16 * Math.sin(elapsed * 1.1 + i * 2.2)) * (0.7 + 0.3 * ps);
    });
  }

  render(_dt: number, elapsed: number) {
    this.gradePass.uniforms.uTime.value = elapsed;
    this.composer.render();
  }

  dispose() {
    this.disposed = true;
    this.clearMedia();
    for (const [name, fn] of this.listeners) this.video.removeEventListener(name, fn);
    this.listeners = [];
    this.videoTexture.dispose();
    if (this.posterTex) this.posterTex.dispose();
    disposeObject(this.scene);
    this.composer.dispose();
  }
}