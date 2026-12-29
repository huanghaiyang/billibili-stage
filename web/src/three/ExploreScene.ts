import * as THREE from "three";
import { RoundedBoxGeometry } from "three/examples/jsm/geometries/RoundedBoxGeometry.js";
import { EffectComposer } from "three/examples/jsm/postprocessing/EffectComposer.js";
import { RenderPass } from "three/examples/jsm/postprocessing/RenderPass.js";
import { UnrealBloomPass } from "three/examples/jsm/postprocessing/UnrealBloomPass.js";
import { ShaderPass } from "three/examples/jsm/postprocessing/ShaderPass.js";
import { OutputPass } from "three/examples/jsm/postprocessing/OutputPass.js";
import { imgUrl } from "../api";
import type { StageQuality, VideoCard } from "../types";
import type { StageScene } from "./engine";
import {
  GradeShader,
  NOISE_GLSL,
  clamp,
  damp,
  disposeObject,
  makeGlowMaterial,
} from "./common";

const MAX_CARDS = 18;
const RING_RADIUS = 8.2;
const RING_ZC = -2.4;
const RING_Y = -0.1;
const CARD_W = 3.0;
const CARD_H = 1.69;
const TV_BASE_Y = 2.9;
const TV_Z = 0.35;
const TV_SCALE = 1.45;
const CAM_BASE = new THREE.Vector3(0, 1.0, 14.5);
const CAM_TARGET = new THREE.Vector3(0, 0.8, 0);

export interface ExploreCallbacks {
  onFocusChange: (index: number, item: VideoCard | null, total: number) => void;
  onOpen: (index: number, item: VideoCard) => void;
  onUserInteract?: () => void;
}

interface CardEntry {
  group: THREE.Group;
  mesh: THREE.Mesh;
  material: THREE.ShaderMaterial;
  texture: THREE.Texture | null;
  reveal: number;
  hover: number;
  seed: number;
}

interface RingState {
  mesh: THREE.Mesh;
  baseRotX: number;
  baseRotZ: number;
  speed: number;
  phase: number;
  satellite: THREE.Mesh;
  radius: number;
}

const CARD_VERT = /* glsl */ `
  varying vec2 vUv;
  void main() {
    vUv = uv;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  }
`;

const CARD_FRAG = /* glsl */ `
  precision highp float;
  uniform sampler2D tMap;
  uniform float uHasMap;
  uniform float uAspect;
  uniform float uFocus;
  uniform float uHover;
  uniform float uOpacity;
  uniform float uReveal;
  uniform float uTime;
  uniform float uSeed;
  uniform vec3 uAccentA;
  uniform vec3 uAccentB;
  varying vec2 vUv;
  ${NOISE_GLSL}

  float sdRoundBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
  }

  void main() {
    if (uReveal <= 0.001) discard;
    vec2 p = (vUv - 0.5) * vec2(uAspect, 1.0);
    float d = sdRoundBox(p, vec2(uAspect * 0.5, 0.5), 0.10);
    float shape = smoothstep(0.012, -0.012, d);
    if (shape <= 0.001) discard;

    vec3 col;
    if (uHasMap > 0.5) {
      col = texture2D(tMap, vUv).rgb;
    } else {
      vec2 np = vUv * vec2(3.2, 2.0) + uSeed * 4.7;
      float g = fbm(np + vec2(uTime * 0.06 + uSeed, -uTime * 0.03));
      float g2 = fbm(np * 2.1 - vec2(uTime * 0.05, uSeed));
      col = mix(vec3(0.045, 0.06, 0.16), uAccentA * 0.62, smoothstep(0.25, 0.85, g + vUv.x * 0.25));
      col = mix(col, uAccentB * 0.42, smoothstep(0.45, 1.0, g2 + (1.0 - vUv.y) * 0.25) * 0.65);
      col *= 0.72 + 0.28 * smoothstep(0.0, 0.9, vUv.y);
      // 白色播放三角
      vec2 tp = (vUv - vec2(0.5, 0.5)) * vec2(uAspect, 1.0);
      tp.y -= 0.0;
      vec2 A = vec2(-0.09, -0.13), B = vec2(-0.09, 0.13), C = vec2(0.15, 0.0);
      float c1 = (B.x - A.x) * (tp.y - A.y) - (B.y - A.y) * (tp.x - A.x);
      float c2 = (C.x - B.x) * (tp.y - B.y) - (C.y - B.y) * (tp.x - B.x);
      float c3 = (A.x - C.x) * (tp.y - C.y) - (A.y - C.y) * (tp.x - C.x);
      if (c1 < 0.0 && c2 < 0.0 && c3 > 0.0) col = vec3(0.96, 0.97, 1.0);
      // 环形描边
      float ringD = abs(length(tp) - 0.21);
      if (ringD < 0.012 && !(c1 < 0.0 && c2 < 0.0 && c3 > 0.0)) col = mix(col, uAccentB, 0.7);
    }

    // 底部压暗渐变，让卡片更有海报感
    float shade = smoothstep(0.42, 0.0, vUv.y);
    col *= mix(1.0, 0.52, shade * 0.75);

    // 非聚焦卡片整体压暗；聚焦/悬停提亮
    col *= mix(0.40, 1.0, uFocus);
    col *= 1.0 + uHover * 0.10;

    // 全息扫光
    float sweep = 0.5 + 0.5 * sin(vUv.x * 3.4 + vUv.y * 2.1 - uTime * 0.85 + uSeed * 3.0);
    col += mix(uAccentA, uAccentB, vUv.x) * 0.055 * sweep * (0.35 + uFocus + uHover);
    float sheen = smoothstep(0.10, 0.0, abs((vUv.x * 0.85 + vUv.y * 0.7) - (0.55 + 0.4 * sin(uTime * 0.55 + uSeed * 5.0))));
    col += vec3(1.0, 0.92, 0.98) * sheen * (0.05 + 0.10 * uHover + 0.05 * uFocus);

    // 圆角发光边框
    vec3 borderCol = mix(uAccentA, uAccentB, clamp(vUv.x + 0.16 * sin(uTime * 0.8 + uSeed * 2.0), 0.0, 1.0));
    float borderMask = smoothstep(-0.075, -0.012, d) * (1.0 - smoothstep(-0.012, 0.0, d));
    float borderGlow = borderMask * (0.45 + 1.55 * uFocus + 1.1 * uHover);
    col = mix(col, borderCol, clamp(borderMask * (0.45 + 0.45 * uFocus + 0.25 * uHover), 0.0, 0.88));
    col += borderCol * borderGlow * 0.95;

    // 内侧细线
    float innerLine = smoothstep(-0.098, -0.086, d) * (1.0 - smoothstep(-0.080, -0.068, d));
    col += borderCol * innerLine * (0.22 + 0.55 * uFocus + 0.3 * uHover);

    float alpha = shape * uOpacity * smoothstep(0.0, 0.35, uReveal);
    gl_FragColor = vec4(col, alpha);
  }
`;

const NEBULA_VERT = /* glsl */ `
  varying vec3 vDir;
  void main() {
    vDir = position;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  }
`;

const NEBULA_FRAG = /* glsl */ `
  precision highp float;
  uniform float uTime;
  uniform vec3 uTop;
  uniform vec3 uMid;
  uniform vec3 uBottom;
  uniform vec3 uAccentA;
  uniform vec3 uAccentB;
  varying vec3 vDir;
  ${NOISE_GLSL}
  void main() {
    vec3 d = normalize(vDir);
    vec2 p = d.xy / (abs(d.z) + 0.6) * 1.35;
    float n1 = fbm(p * 1.25 + vec2(uTime * 0.012, 0.0) + 1.7);
    float n2 = fbm(p * 2.2 - vec2(0.0, uTime * 0.009) + 4.2);
    float n3 = fbm(p * 4.0 + vec2(uTime * 0.006, 2.1));
    vec3 col = mix(uBottom, uTop, smoothstep(-0.75, 0.75, d.y));
    col = mix(col, uMid, smoothstep(0.32, 0.85, n1 + n3 * 0.25) * 0.62);
    float glowA = pow(max(0.0, dot(d, normalize(vec3(-0.52, 0.42, -0.74)))), 3.0);
    col += uAccentA * glowA * (0.13 + 0.34 * n2);
    float glowB = pow(max(0.0, dot(d, normalize(vec3(0.58, -0.28, -0.76)))), 3.2);
    col += uAccentB * glowB * (0.09 + 0.25 * n1);
    float ridge = pow(max(0.0, 1.0 - abs(n1 - n2) * 3.2), 5.0);
    col += mix(uAccentA, uAccentB, n3) * ridge * 0.12;
    gl_FragColor = vec4(col * 0.72, 1.0);
  }
`;

const STAR_VERT = /* glsl */ `
  attribute float aSize;
  attribute float aPhase;
  attribute vec3 aColor;
  uniform float uTime;
  uniform float uPixelRatio;
  varying vec3 vColor;
  varying float vTwinkle;
  void main() {
    vec4 mv = modelViewMatrix * vec4(position, 1.0);
    float tw = 0.65 + 0.35 * sin(uTime * 1.4 + aPhase * 6.2831);
    vTwinkle = tw;
    vColor = aColor;
    gl_PointSize = aSize * uPixelRatio * (110.0 / max(4.0, -mv.z)) * (0.75 + 0.35 * tw);
    gl_Position = projectionMatrix * mv;
  }
`;

const STAR_FRAG = /* glsl */ `
  precision highp float;
  varying vec3 vColor;
  varying float vTwinkle;
  void main() {
    vec2 c = gl_PointCoord - 0.5;
    float d = length(c);
    float a = smoothstep(0.5, 0.0, d);
    a = pow(a, 2.4);
    gl_FragColor = vec4(vColor * (0.8 + 0.9 * vTwinkle), a);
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
    p.x += sin(uTime * 0.24 + aPhase * 21.0) * 0.55;
    p.y += sin(uTime * 0.33 + aPhase * 15.0) * 0.45;
    p.z += cos(uTime * 0.19 + aPhase * 11.0) * 0.5;
    vec4 mv = modelViewMatrix * vec4(p, 1.0);
    vColor = aColor;
    vAlpha = 0.45 + 0.4 * sin(uTime * 0.9 + aPhase * 8.0);
    gl_PointSize = aSize * uPixelRatio * (72.0 / max(2.0, -mv.z));
    gl_Position = projectionMatrix * mv;
  }
`;

const DUST_FRAG = /* glsl */ `
  precision highp float;
  varying vec3 vColor;
  varying float vAlpha;
  void main() {
    vec2 c = gl_PointCoord - 0.5;
    float a = smoothstep(0.5, 0.05, length(c));
    a = pow(a, 1.7) * vAlpha;
    gl_FragColor = vec4(vColor, a);
  }
`;

const TV_SCREEN_VERT = /* glsl */ `
  varying vec2 vUv;
  void main() {
    vUv = uv;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  }
`;

const TV_SCREEN_FRAG = /* glsl */ `
  precision highp float;
  uniform float uTime;
  uniform float uPulse;
  varying vec2 vUv;
  ${NOISE_GLSL}
  void main() {
    vec2 p = vUv - 0.5;
    float t = uTime;
    vec3 pink = vec3(1.0, 0.22, 0.48);
    vec3 violet = vec3(0.50, 0.20, 1.0);
    vec3 cyan = vec3(0.08, 0.72, 1.0);
    float w = fbm(p * vec2(3.4, 2.4) + vec2(t * 0.13, -t * 0.09));
    float w2 = fbm(p * 5.5 + vec2(-t * 0.08, t * 0.11) + 3.1);
    vec3 col = mix(violet * 0.55, pink * 0.92, smoothstep(0.28, 0.78, w + p.y * 0.36));
    col = mix(col, cyan * 0.80, smoothstep(0.52, 0.95, w2 + (vUv.x * 0.45 - vUv.y * 0.5)) * 0.62);
    float glint = smoothstep(0.17, 0.0, abs((vUv.x * 0.9 + vUv.y * 0.78) - 0.72 - 0.2 * sin(t * 0.35))) * 0.38 + 0.07;
    col += glint * vec3(1.0, 0.86, 0.94);
    float scan = 0.94 + 0.06 * sin(vUv.y * 240.0 + t * 6.0);
    col *= scan;
    float vig = smoothstep(0.88, 0.22, length(p * vec2(1.05, 1.0)));
    col *= mix(0.52, 1.0, vig);
    col *= 0.80 + 0.20 * uPulse;
    gl_FragColor = vec4(col, 1.0);
  }
`;

/** 发现页「星轨画廊」：3D 小电视核心 + 环绕星轨的封面卡片 + 星云粒子 + 辉光后处理。 */
export class ExploreScene implements StageScene {
  readonly scene = new THREE.Scene();
  readonly camera: THREE.PerspectiveCamera;
  private composer!: EffectComposer;
  private renderPass!: RenderPass;
  private bloomPass!: UnrealBloomPass;
  private gradePass!: ShaderPass;

  private nebulaMat!: THREE.ShaderMaterial;
  private starMat!: THREE.ShaderMaterial;
  private dustMat!: THREE.ShaderMaterial;
  private starGeo!: THREE.BufferGeometry;
  private dustGeo!: THREE.BufferGeometry;
  private starCount = 0;
  private dustCount = 0;
  private starField!: THREE.Points;
  private dustField!: THREE.Points;

  private tvGroup = new THREE.Group();
  private tvScreenMat!: THREE.ShaderMaterial;
  private tvBody!: THREE.Mesh;
  private eyes: THREE.Mesh[] = [];
  private eyeBase: { x: number; y: number }[] = [];
  private haloMat!: THREE.ShaderMaterial;
  private haloMesh!: THREE.Mesh;
  private rings: RingState[] = [];
  private envTex: THREE.Texture | null = null;

  private cardRoot = new THREE.Group();
  private cards: CardEntry[] = [];
  private items: VideoCard[] = [];
  private selected = 0;
  private hovered = -1;
  private rotCurrent = 0;
  private rotTarget = 0;
  private stepAngle = (Math.PI * 2) / MAX_CARDS;

  private raycaster = new THREE.Raycaster();
  private ndc = new THREE.Vector2();
  private press: { x: number; y: number; startRot: number; moved: boolean; card: number } | null = null;
  private ringDragging = false;
  private lastPointer = { x: 0, y: 0 };
  private lastWheelAt = 0;

  private autoRotate = true;
  private idleTimer = 0;
  private pixelRatio = 1;
  private loadToken = 0;
  private attached = false;
  private quality: StageQuality = "balanced";
  private pointerNow = new THREE.Vector2(0, 0);
  private active = false;
  private time = 0;

  constructor(
    private readonly renderer: THREE.WebGLRenderer,
    private readonly callbacks: ExploreCallbacks,
  ) {
    this.camera = new THREE.PerspectiveCamera(42, 16 / 10, 0.1, 140);
    this.camera.position.copy(CAM_BASE);
    this.camera.lookAt(CAM_TARGET);
    this.scene.add(this.tvGroup, this.cardRoot);
    this.buildEnvironment();
    this.buildBackground();
    this.buildTV();
    this.setupComposer(1, 1);
  }

  // ------------------------------------------------------------------
  // 场景搭建
  // ------------------------------------------------------------------

  private buildEnvironment() {
    try {
      const pmrem = new THREE.PMREMGenerator(this.renderer);
      const envScene = new THREE.Scene();
      envScene.background = new THREE.Color(0x05060f);
      const shell = new THREE.Mesh(
        new THREE.SphereGeometry(24, 16, 12),
        new THREE.MeshBasicMaterial({ color: 0x0a0e22, side: THREE.BackSide }),
      );
      envScene.add(shell);
      const addPanel = (color: number, mult: number, pos: [number, number, number], size: [number, number], ry: number) => {
        const mat = new THREE.MeshBasicMaterial({ color: new THREE.Color(color).multiplyScalar(mult), side: THREE.DoubleSide });
        const mesh = new THREE.Mesh(new THREE.PlaneGeometry(size[0], size[1]), mat);
        mesh.position.set(...pos);
        mesh.rotation.y = ry;
        envScene.add(mesh);
      };
      addPanel(0xff5c9a, 3.2, [-9, 3, 2], [7, 9], Math.PI / 2.4);
      addPanel(0x2ad4ff, 3.0, [9, 2, 2], [7, 9], -Math.PI / 2.4);
      addPanel(0xffffff, 2.6, [0, 10, 3], [9, 2.2], 0);
      addPanel(0x7c5cff, 1.8, [0, -6, -8], [12, 4], 0);
      const rt = pmrem.fromScene(envScene, 0.045);
      this.envTex = rt.texture;
      this.scene.environment = this.envTex;
      pmrem.dispose();
      envScene.traverse((o) => {
        const m = o as THREE.Mesh;
        if (m.geometry) m.geometry.dispose();
        if (m.material) (m.material as THREE.Material).dispose();
      });
    } catch (err) {
      console.warn("[BiliStage] 环境反射贴图生成失败，使用纯灯光照明", err);
    }
  }

  private buildBackground() {
    // 星云穹顶
    const nebulaMat = new THREE.ShaderMaterial({
      uniforms: {
        uTime: { value: 0 },
        uTop: { value: new THREE.Color(0x0a0c24) },
        uMid: { value: new THREE.Color(0x231143) },
        uBottom: { value: new THREE.Color(0x050b1c) },
        uAccentA: { value: new THREE.Color(0xfb5c99) },
        uAccentB: { value: new THREE.Color(0x1cc7ee) },
      },
      vertexShader: NEBULA_VERT,
      fragmentShader: NEBULA_FRAG,
      side: THREE.BackSide,
      depthWrite: false,
      fog: false,
    });
    this.nebulaMat = nebulaMat;
    const nebula = new THREE.Mesh(new THREE.SphereGeometry(70, 40, 28), nebulaMat);
    nebula.renderOrder = -10;
    this.scene.add(nebula);

    // 星空点云
    const starCount = 1100;
    const sPos = new Float32Array(starCount * 3);
    const sSize = new Float32Array(starCount);
    const sPhase = new Float32Array(starCount);
    const sColor = new Float32Array(starCount * 3);
    const palette = [
      new THREE.Color(0xf6f7ff),
      new THREE.Color(0xbfd8ff),
      new THREE.Color(0xffb7d4),
      new THREE.Color(0x90ecff),
    ];
    for (let i = 0; i < starCount; i++) {
      const r = 20 + Math.random() * 34;
      const theta = Math.random() * Math.PI * 2;
      const phi = Math.acos(2 * Math.random() - 1);
      sPos[i * 3] = r * Math.sin(phi) * Math.cos(theta);
      sPos[i * 3 + 1] = r * Math.cos(phi) * 0.8 + 3;
      sPos[i * 3 + 2] = r * Math.sin(phi) * Math.sin(theta) - 6;
      sSize[i] = 1.0 + Math.pow(Math.random(), 2.4) * 2.8;
      sPhase[i] = Math.random();
      const col = palette[Math.floor(Math.random() * palette.length)];
      sColor[i * 3] = col.r;
      sColor[i * 3 + 1] = col.g;
      sColor[i * 3 + 2] = col.b;
    }
    const starGeo = new THREE.BufferGeometry();
    starGeo.setAttribute("position", new THREE.BufferAttribute(sPos, 3));
    starGeo.setAttribute("aSize", new THREE.BufferAttribute(sSize, 1));
    starGeo.setAttribute("aPhase", new THREE.BufferAttribute(sPhase, 1));
    starGeo.setAttribute("aColor", new THREE.BufferAttribute(sColor, 3));
    const starMat = new THREE.ShaderMaterial({
      uniforms: { uTime: { value: 0 }, uPixelRatio: { value: 1 } },
      vertexShader: STAR_VERT,
      fragmentShader: STAR_FRAG,
      transparent: true,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
      toneMapped: false,
    });
    this.starGeo = starGeo;
    this.starMat = starMat;
    this.starCount = starCount;
    this.starField = new THREE.Points(starGeo, starMat);
    this.starField.frustumCulled = false;
    this.starField.renderOrder = -5;
    this.scene.add(this.starField);

    // 近景浮尘
    const dustCount = 190;
    const dPos = new Float32Array(dustCount * 3);
    const dSize = new Float32Array(dustCount);
    const dPhase = new Float32Array(dustCount);
    const dColor = new Float32Array(dustCount * 3);
    const dustPalette = [
      new THREE.Color(0xffc4dc),
      new THREE.Color(0x9ee9ff),
      new THREE.Color(0xe8e6ff),
      new THREE.Color(0xcdb2ff),
    ];
    for (let i = 0; i < dustCount; i++) {
      dPos[i * 3] = (Math.random() - 0.5) * 22;
      dPos[i * 3 + 1] = -2.8 + Math.random() * 9.0;
      dPos[i * 3 + 2] = -4 + Math.random() * 13;
      dSize[i] = 0.55 + Math.random() * 1.25;
      dPhase[i] = Math.random();
      const col = dustPalette[Math.floor(Math.random() * dustPalette.length)];
      dColor[i * 3] = col.r;
      dColor[i * 3 + 1] = col.g;
      dColor[i * 3 + 2] = col.b;
    }
    const dustGeo = new THREE.BufferGeometry();
    dustGeo.setAttribute("position", new THREE.BufferAttribute(dPos, 3));
    dustGeo.setAttribute("aSize", new THREE.BufferAttribute(dSize, 1));
    dustGeo.setAttribute("aPhase", new THREE.BufferAttribute(dPhase, 1));
    dustGeo.setAttribute("aColor", new THREE.BufferAttribute(dColor, 3));
    const dustMat = new THREE.ShaderMaterial({
      uniforms: { uTime: { value: 0 }, uPixelRatio: { value: 1 } },
      vertexShader: DUST_VERT,
      fragmentShader: DUST_FRAG,
      transparent: true,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
      toneMapped: false,
    });
    this.dustGeo = dustGeo;
    this.dustMat = dustMat;
    this.dustCount = dustCount;
    this.dustField = new THREE.Points(dustGeo, dustMat);
    this.dustField.frustumCulled = false;
    this.dustField.renderOrder = 40;
    this.scene.add(this.dustField);
  }

  private buildTV() {
    const g = this.tvGroup;
    g.position.set(0, TV_BASE_Y, TV_Z);
    g.scale.setScalar(TV_SCALE);

    // 背后大光晕（世界坐标，不随电视浮动）
    this.haloMat = makeGlowMaterial(0xfb5c99, 0x2ad4ff, 0.72, 2.2);
    const halo = new THREE.Mesh(new THREE.PlaneGeometry(9.4, 7.6), this.haloMat);
    halo.position.set(0, TV_BASE_Y - 0.05, TV_Z - 1.15);
    halo.renderOrder = -2;
    this.haloMesh = halo;
    this.scene.add(halo);

    // 小电视机身
    const bodyMat = new THREE.MeshPhysicalMaterial({
      color: 0x161a34,
      metalness: 0.62,
      roughness: 0.24,
      clearcoat: 1.0,
      clearcoatRoughness: 0.16,
      emissive: 0x0b0d22,
      emissiveIntensity: 0.6,
      envMapIntensity: 1.15,
    });
    const body = new THREE.Mesh(new RoundedBoxGeometry(2.6, 1.95, 0.62, 6, 0.34), bodyMat);
    this.tvBody = body;
    g.add(body);

    // 机身高光描边（略微放大的背面壳体）
    const rimMat = new THREE.MeshBasicMaterial({ color: 0x5b3b7a, side: THREE.BackSide, transparent: true, opacity: 0.55 });
    const rim = new THREE.Mesh(new RoundedBoxGeometry(2.67, 2.02, 0.68, 6, 0.37), rimMat);
    g.add(rim);

    // 屏幕
    this.tvScreenMat = new THREE.ShaderMaterial({
      uniforms: { uTime: { value: 0 }, uPulse: { value: 1 } },
      vertexShader: TV_SCREEN_VERT,
      fragmentShader: TV_SCREEN_FRAG,
    });
    const screen = new THREE.Mesh(new RoundedBoxGeometry(2.1, 1.36, 0.06, 5, 0.2), this.tvScreenMat);
    screen.position.set(0, 0.0, 0.315);
    g.add(screen);

    // 眼睛（胶囊，会跟随指针并眨眼）
    const eyeMat = new THREE.MeshBasicMaterial({ color: new THREE.Color(0xf7f9ff).multiplyScalar(1.12) });
    const eyeGeo = new THREE.CapsuleGeometry(0.085, 0.22, 6, 14);
    for (const sx of [-0.34, 0.34]) {
      const eye = new THREE.Mesh(eyeGeo, eyeMat);
      eye.position.set(sx, 0.04, 0.36);
      g.add(eye);
      this.eyes.push(eye);
      this.eyeBase.push({ x: sx, y: 0.04 });
    }

    // 腮红
    const cheekMat = new THREE.MeshBasicMaterial({ color: 0xfb6a9c, transparent: true, opacity: 0.82 });
    const cheekGeo = new THREE.CapsuleGeometry(0.055, 0.13, 4, 10);
    for (const sx of [-0.72, 0.72]) {
      const cheek = new THREE.Mesh(cheekGeo, cheekMat);
      cheek.rotation.z = Math.PI / 2;
      cheek.position.set(sx, -0.25, 0.355);
      cheek.scale.set(1.0, 1.0, 0.45);
      g.add(cheek);
    }

    // 天线 + 发光圆球
    const antMat = new THREE.MeshPhysicalMaterial({
      color: 0xf0f2ff,
      metalness: 0.25,
      roughness: 0.3,
      clearcoat: 0.9,
      emissive: 0x40305f,
      emissiveIntensity: 0.45,
    });
    const antGeo = new THREE.CylinderGeometry(0.038, 0.048, 0.84, 12);
    for (const side of [-1, 1] as const) {
      const ant = new THREE.Mesh(antGeo, antMat);
      ant.position.set(side * 0.79, 1.23, 0);
      ant.rotation.z = -side * 0.63;
      g.add(ant);
      const ballColor = side < 0 ? 0x2ad4ff : 0xfb5c99;
      const ballMat = new THREE.MeshBasicMaterial({ color: new THREE.Color(ballColor).multiplyScalar(2.1) });
      const ball = new THREE.Mesh(new THREE.SphereGeometry(0.135, 20, 16), ballMat);
      ball.position.set(side * 1.04, 1.56, 0);
      g.add(ball);
    }

    // 灯光
    const hemi = new THREE.HemisphereLight(0xa9c8ff, 0x1d1030, 1.15);
    this.scene.add(hemi);
    const key = new THREE.DirectionalLight(0xffffff, 2.1);
    key.position.set(2.5, 5.5, 8);
    this.scene.add(key);
    const pinkLight = new THREE.PointLight(0xff5c9a, 42, 16, 2);
    pinkLight.position.set(-2.8, 4.2, 3.0);
    this.scene.add(pinkLight);
    const cyanLight = new THREE.PointLight(0x2ad4ff, 36, 16, 2);
    cyanLight.position.set(2.9, 2.4, 3.2);
    this.scene.add(cyanLight);

    // 环绕电视的轨道环 + 卫星光点
    const ringDefs: { radius: number; color: number; opacity: number; rotX: number; rotZ: number; speed: number; phase: number; thick: number }[] = [
      { radius: 2.55, color: 0xfb6a9e, opacity: 0.9, rotX: 1.22, rotZ: 0.22, speed: 0.65, phase: 0.4, thick: 0.016 },
      { radius: 2.95, color: 0x35d6f5, opacity: 0.62, rotX: 1.04, rotZ: -0.42, speed: -0.48, phase: 2.1, thick: 0.013 },
      { radius: 3.4, color: 0xa678ff, opacity: 0.36, rotX: 1.48, rotZ: 0.8, speed: 0.34, phase: 4.4, thick: 0.011 },
    ];
    for (const def of ringDefs) {
      const mat = new THREE.MeshBasicMaterial({
        color: new THREE.Color(def.color).multiplyScalar(1.55),
        transparent: true,
        opacity: def.opacity,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
        toneMapped: false,
      });
      const ring = new THREE.Mesh(new THREE.TorusGeometry(def.radius, def.thick, 8, 180), mat);
      ring.position.set(0, TV_BASE_Y, TV_Z);
      ring.rotation.set(def.rotX, 0, def.rotZ);
      ring.renderOrder = 6;
      this.scene.add(ring);
      const satMat = new THREE.MeshBasicMaterial({
        color: new THREE.Color(def.color).multiplyScalar(2.2),
        transparent: true,
        opacity: 0.95,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
        toneMapped: false,
      });
      const sat = new THREE.Mesh(new THREE.SphereGeometry(0.075, 12, 10), satMat);
      ring.add(sat);
      this.rings.push({
        mesh: ring,
        baseRotX: def.rotX,
        baseRotZ: def.rotZ,
        speed: def.speed,
        phase: def.phase,
        satellite: sat,
        radius: def.radius,
      });
    }
  }

  private setupComposer(width: number, height: number) {
    this.composer = new EffectComposer(this.renderer);
    this.renderPass = new RenderPass(this.scene, this.camera);
    this.composer.addPass(this.renderPass);
    this.bloomPass = new UnrealBloomPass(new THREE.Vector2(width, height), 0.46, 0.62, 0.76);
    this.composer.addPass(this.bloomPass);
    this.gradePass = new ShaderPass(GradeShader);
    this.gradePass.uniforms.uVignette.value = 0.58;
    this.gradePass.uniforms.uGrain.value = 0.022;
    this.gradePass.uniforms.uAberration.value = 0.0012;
    this.gradePass.uniforms.uSaturation.value = 1.08;
    this.composer.addPass(this.gradePass);
    this.composer.addPass(new OutputPass());
  }

  // ------------------------------------------------------------------
  // 对外数据接口
  // ------------------------------------------------------------------

  setItems(items: VideoCard[]) {
    this.loadToken += 1;
    const token = this.loadToken;
    // 清理旧卡片
    for (const c of this.cards) {
      c.texture?.dispose();
    }
    disposeObject(this.cardRoot);
    this.cardRoot.clear();
    this.cards = [];
    this.items = items.slice(0, MAX_CARDS);
    this.selected = 0;
    this.hovered = -1;
    this.rotCurrent = 0;
    this.rotTarget = 0;
    this.press = null;
    this.ringDragging = false;
    this.idleTimer = 0;
    const n = this.items.length;
    this.stepAngle = n > 0 ? (Math.PI * 2) / n : (Math.PI * 2) / MAX_CARDS;
    this.lastPointer = { x: 0, y: 0 };

    const loader = new THREE.TextureLoader();
    const accents: [number, number][] = [
      [0xfb7299, 0x22d3ee],
      [0x22d3ee, 0xa855f7],
      [0xa855f7, 0xfb7299],
      [0xfbbf24, 0xfb7299],
      [0x34d399, 0x22d3ee],
    ];
    this.items.forEach((item, i) => {
      const pair = accents[i % accents.length];
      const material = new THREE.ShaderMaterial({
        uniforms: {
          tMap: { value: null },
          uHasMap: { value: 0 },
          uAspect: { value: CARD_W / CARD_H },
          uFocus: { value: i === 0 ? 1 : 0 },
          uHover: { value: 0 },
          uOpacity: { value: 0 },
          uReveal: { value: 0 },
          uTime: { value: 0 },
          uSeed: { value: (i * 0.6180339) % 1 },
          uAccentA: { value: new THREE.Color(pair[0]) },
          uAccentB: { value: new THREE.Color(pair[1]) },
        },
        vertexShader: CARD_VERT,
        fragmentShader: CARD_FRAG,
        transparent: true,
        depthWrite: false,
        side: THREE.DoubleSide,
        toneMapped: true,
      });
      const mesh = new THREE.Mesh(new THREE.PlaneGeometry(CARD_W, CARD_H, 1, 1), material);
      mesh.userData.index = i;
      const group = new THREE.Group();
      group.add(mesh);
      group.visible = false;
      this.cardRoot.add(group);
      const entry: CardEntry = {
        group,
        mesh,
        material,
        texture: null,
        reveal: -i * 0.045,
        hover: 0,
        seed: (i * 0.6180339) % 1,
      };
      this.cards.push(entry);
      const url = imgUrl(item.pic, 640, 360);
      if (url) {
        loader.load(
          url,
          (tex) => {
            if (token !== this.loadToken || !this.cards.includes(entry)) {
              tex.dispose();
              return;
            }
            tex.colorSpace = THREE.SRGBColorSpace;
            tex.anisotropy = Math.min(4, this.renderer.capabilities.getMaxAnisotropy());
            tex.generateMipmaps = true;
            tex.minFilter = THREE.LinearMipmapLinearFilter;
            tex.magFilter = THREE.LinearFilter;
            entry.texture = tex;
            material.uniforms.tMap.value = tex;
            material.uniforms.uHasMap.value = 1;
          },
          undefined,
          () => {
            /* 封面加载失败时保留程序化占位画面 */
          },
        );
      }
    });
    this.emitFocus();
  }

  getItems(): VideoCard[] {
    return this.items;
  }

  getSelectedIndex(): number {
    return this.selected;
  }

  getSelectedItem(): VideoCard | null {
    return this.items[this.selected] ?? null;
  }

  setAutoRotate(on: boolean) {
    this.autoRotate = on;
    this.idleTimer = 0;
  }

  select(index: number, user = true) {
    const n = this.items.length;
    if (n === 0) return;
    const next = ((index % n) + n) % n;
    const base = -next * this.stepAngle;
    const twoPi = Math.PI * 2;
    const target = base + Math.round((this.rotTarget - base) / twoPi) * twoPi;
    this.rotTarget = target;
    if (next !== this.selected) {
      this.selected = next;
      this.emitFocus();
    }
    if (user) this.markInteract();
  }

  next() {
    if (this.items.length === 0) return;
    this.select(this.selected + 1);
  }

  prev() {
    if (this.items.length === 0) return;
    this.select(this.selected - 1);
  }

  openSelected() {
    const item = this.getSelectedItem();
    if (item) this.callbacks.onOpen(this.selected, item);
  }

  private markInteract() {
    this.idleTimer = 0;
    this.callbacks.onUserInteract?.();
  }

  private emitFocus() {
    this.callbacks.onFocusChange(this.selected, this.getSelectedItem(), this.items.length);
  }

  // ------------------------------------------------------------------
  // StageScene 生命周期
  // ------------------------------------------------------------------

  setupInitialSize(width: number, height: number, pixelRatio: number) {
    this.resize(width, height, pixelRatio);
  }

  resize(width: number, height: number, pixelRatio: number) {
    this.lastW = width;
    this.lastH = height;
    this.pixelRatio = pixelRatio;
    this.camera.aspect = width / Math.max(1, height);
    this.camera.updateProjectionMatrix();
    this.composer.setPixelRatio(pixelRatio);
    this.composer.setSize(width, height);
    this.bloomPass.resolution.set(width * pixelRatio * 0.5, height * pixelRatio * 0.5);
    this.starMat.uniforms.uPixelRatio.value = pixelRatio;
    this.dustMat.uniforms.uPixelRatio.value = pixelRatio;
  }

  setQuality(quality: StageQuality, bloomEnabled: boolean, particleScale: number, glowEnabled = true) {
    this.quality = quality;
    this.bloomPass.enabled = bloomEnabled && glowEnabled;
    this.haloMesh.visible = glowEnabled;
    this.bloomPass.strength = quality === "high" ? 0.52 : 0.44;
    this.bloomPass.radius = quality === "high" ? 0.68 : 0.6;
    this.bloomPass.threshold = quality === "high" ? 0.72 : 0.78;
    this.starGeo.setDrawRange(0, Math.max(120, Math.floor(this.starCount * particleScale)));
    this.dustGeo.setDrawRange(0, Math.max(40, Math.floor(this.dustCount * particleScale)));
    this.gradePass.uniforms.uGrain.value = quality === "high" ? 0.018 : quality === "low" ? 0.012 : 0.022;
    this.gradePass.uniforms.uAberration.value = quality === "low" ? 0.0006 : 0.0012;
  }

  activate() {
    this.active = true;
    this.idleTimer = 0;
    this.renderer.domElement.style.cursor = "grab";
  }

  deactivate() {
    this.active = false;
    this.press = null;
    this.ringDragging = false;
    this.hovered = -1;
    this.renderer.domElement.style.cursor = "default";
  }

  // ------------------------------------------------------------------
  // 输入
  // ------------------------------------------------------------------

  onPointerMove(_nx: number, _ny: number, px: number, py: number) {
    if (!this.active) return;
    this.lastPointer = { x: px, y: py };
    if (this.press) {
      const dx = px - this.press.x;
      if (!this.press.moved && Math.abs(dx) > 5) {
        this.press.moved = true;
        this.ringDragging = true;
        this.callbacks.onUserInteract?.();
      }
      if (this.press.moved) {
        this.rotTarget = this.press.startRot + dx * 0.0042;
        this.idleTimer = 0;
        const n = this.items.length;
        if (n > 0) {
          const s = ((Math.round(-this.rotTarget / this.stepAngle) % n) + n) % n;
          if (s !== this.selected) {
            this.selected = s;
            this.emitFocus();
          }
        }
        this.renderer.domElement.style.cursor = "grabbing";
        return;
      }
    }
    const hit = this.pick(px, py);
    this.hovered = hit;
    this.renderer.domElement.style.cursor = hit >= 0 ? "pointer" : "grab";
  }

  onPointerDown(_nx: number, _ny: number, px: number, py: number, button: number) {
    if (!this.active || button !== 0) return;
    const hit = this.pick(px, py);
    this.press = { x: px, y: py, startRot: this.rotTarget, moved: false, card: hit };
    this.ringDragging = false;
  }

  onPointerUp(_nx: number, _ny: number, px: number, py: number, button: number) {
    if (!this.active || button !== 0) return;
    const press = this.press;
    this.press = null;
    if (!press) return;
    if (press.moved) {
      this.ringDragging = false;
      // 吸附到最近卡片
      const n = this.items.length;
      if (n > 0) {
        const base = -this.selected * this.stepAngle;
        const twoPi = Math.PI * 2;
        this.rotTarget = base + Math.round((this.rotTarget - base) / twoPi) * twoPi;
      }
      this.markInteract();
      this.renderer.domElement.style.cursor = "grab";
      return;
    }
    const hit = this.pick(px, py);
    const idx = hit >= 0 ? hit : press.card;
    if (idx < 0) return;
    const item = this.items[idx];
    if (!item) return;
    if (idx === this.selected) {
      this.markInteract();
      this.callbacks.onOpen(idx, item);
    } else {
      this.select(idx, true);
    }
  }

  onWheel(deltaY: number) {
    if (!this.active) return;
    const now = performance.now();
    if (now - this.lastWheelAt < 170) return;
    this.lastWheelAt = now;
    if (Math.abs(deltaY) < 1) return;
    if (deltaY > 0) this.next();
    else this.prev();
  }

  private pick(px: number, py: number): number {
    if (this.items.length === 0) return -1;
    const { width, height } = { width: this.lastW, height: this.lastH };
    if (width <= 0 || height <= 0) return -1;
    this.ndc.set((px / width) * 2 - 1, -((py / height) * 2 - 1));
    this.raycaster.setFromCamera(this.ndc, this.camera);
    const meshes = this.cards.filter((c) => c.group.visible).map((c) => c.mesh);
    const hits = this.raycaster.intersectObjects(meshes, false);
    for (const h of hits) {
      const idx = h.object.userData.index as number;
      const entry = this.cards[idx];
      if (entry && entry.material.uniforms.uOpacity.value > 0.25) {
        // 忽略卡片圆角外区域的命中，避免遮住相邻卡片
        if (h.uv && this.insideCard(h.uv.x, h.uv.y)) return idx;
      }
    }
    return -1;
  }

  private insideCard(u: number, v: number): boolean {
    const aspect = CARD_W / CARD_H;
    const px = (u - 0.5) * aspect;
    const py = v - 0.5;
    const r = 0.10;
    const qx = Math.abs(px) - (aspect * 0.5 - r);
    const qy = Math.abs(py) - (0.5 - r);
    const d = Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - r;
    return d < 0.0;
  }

  private lastW = 1;
  private lastH = 1;

  // ------------------------------------------------------------------
  // 每帧更新
  // ------------------------------------------------------------------

  update(dt: number, elapsed: number, pointer: THREE.Vector2) {
    this.time = elapsed;
    this.pointerNow.copy(pointer);
    const n = this.items.length;

    // 相机视差
    const camX = pointer.x * 0.3;
    const camY = CAM_BASE.y + pointer.y * 0.16;
    this.camera.position.x = damp(this.camera.position.x, camX, 2.4, dt);
    this.camera.position.y = damp(this.camera.position.y, camY, 2.4, dt);
    this.camera.position.z = CAM_BASE.z;
    this.camera.lookAt(CAM_TARGET);

    // 自动旋转
    if (this.autoRotate && !this.press && this.hovered < 0 && n > 1) {
      this.idleTimer += dt;
      if (this.idleTimer > 5.4) {
        this.idleTimer = 0;
        this.select(this.selected + 1, false);
      }
    }

    // 星轨旋转插值
    const lambda = this.ringDragging ? 14 : 5.6;
    this.rotCurrent = damp(this.rotCurrent, this.rotTarget, lambda, dt);

    // 背景与电视动画
    this.nebulaMat.uniforms.uTime.value = elapsed;
    this.starMat.uniforms.uTime.value = elapsed;
    this.dustMat.uniforms.uTime.value = elapsed;
    this.starField.rotation.y = elapsed * 0.008;
    this.haloMat.uniforms.uTime.value = elapsed;
    this.haloMesh.position.x = pointer.x * 0.35;
    this.haloMesh.position.y = TV_BASE_Y - 0.05 - pointer.y * 0.15;

    const tvBob = Math.sin(elapsed * 0.85) * 0.075;
    this.tvGroup.position.y = TV_BASE_Y + tvBob;
    this.tvGroup.rotation.y = -0.1 + Math.sin(elapsed * 0.42) * 0.11 + pointer.x * 0.22;
    this.tvGroup.rotation.x = pointer.y * 0.06;
    this.tvGroup.rotation.z = Math.sin(elapsed * 0.5) * 0.02;
    this.tvScreenMat.uniforms.uTime.value = elapsed;
    this.tvScreenMat.uniforms.uPulse.value = 0.82 + 0.18 * Math.sin(elapsed * 1.5);

    // 眨眼 + 瞳孔跟随指针
    const cycle = elapsed % 4.7;
    let blink = 1;
    if (cycle > 4.42 && cycle < 4.58) {
      const k = (cycle - 4.42) / 0.16;
      blink = 0.14 + 0.86 * Math.abs(k * 2 - 1);
    }
    this.eyes.forEach((eye, i) => {
      const base = this.eyeBase[i];
      eye.position.x = damp(eye.position.x, base.x + pointer.x * 0.055, 10, dt);
      eye.position.y = damp(eye.position.y, base.y + pointer.y * 0.035, 10, dt);
      eye.scale.y = damp(eye.scale.y, blink, 30, dt);
    });

    // 轨道环与卫星
    for (const ring of this.rings) {
      ring.mesh.rotation.x = ring.baseRotX + Math.sin(elapsed * 0.32 + ring.phase) * 0.07;
      ring.mesh.rotation.z = ring.baseRotZ + Math.sin(elapsed * 0.24 + ring.phase * 1.7) * 0.06;
      const theta = elapsed * ring.speed + ring.phase;
      ring.satellite.position.set(Math.cos(theta) * ring.radius, Math.sin(theta) * ring.radius, 0);
      const s = 0.8 + 0.35 * Math.sin(elapsed * 2.6 + ring.phase * 3.0);
      ring.satellite.scale.setScalar(s);
    }

    // 卡片环形布局
    const step = this.stepAngle;
    const R = RING_RADIUS;
    const zc = RING_ZC;
    for (let i = 0; i < this.cards.length; i++) {
      const entry = this.cards[i];
      const a = i * step + this.rotCurrent;
      const wrapped = Math.atan2(Math.sin(a), Math.cos(a));
      const absAng = Math.abs(wrapped);
      const focus = clamp(1 - absAng / (step * 0.92), 0, 1);
      const x = Math.sin(a) * R;
      const z = zc + Math.cos(a) * R;

      // 入场动画
      if (entry.reveal < 1) entry.reveal = Math.min(1, entry.reveal + dt * 1.7);
      const rv = clamp(entry.reveal, 0, 1);
      const ease = 1 - Math.pow(1 - rv, 3);
      entry.group.visible = entry.reveal > -0.001;

      const depthAlpha = clamp((z - (zc - 2.3)) / 3.0, 0, 1);
      const targetHover = this.hovered === i && !this.ringDragging ? 1 : 0;
      entry.hover = damp(entry.hover, targetHover, 11, dt);

      const scale = (0.84 + 0.24 * focus + 0.05 * entry.hover) * (0.78 + 0.22 * ease);
      const bob = Math.sin(elapsed * 0.9 + i * 1.35) * 0.045 * (1 - focus * 0.7);
      const lift = 0.05 + focus * 0.12 + entry.hover * 0.05;
      entry.group.position.set(x, RING_Y + lift + bob, z);
      entry.group.lookAt(this.camera.position);
      entry.group.rotateY(-Math.sin(wrapped) * 0.2 * (1 - focus * 0.8));
      entry.group.scale.setScalar(scale);

      const u = entry.material.uniforms;
      u.uTime.value = elapsed;
      u.uFocus.value = damp(u.uFocus.value, focus, 14, dt);
      u.uHover.value = entry.hover;
      u.uReveal.value = rv;
      u.uOpacity.value = depthAlpha * ease;
    }
  }

  render(_dt: number, elapsed: number) {
    this.gradePass.uniforms.uTime.value = elapsed;
    this.composer.render();
  }

  dispose() {
    for (const c of this.cards) c.texture?.dispose();
    disposeObject(this.cardRoot);
    disposeObject(this.scene);
    if (this.envTex) this.envTex.dispose();
    this.composer.dispose();
  }
}