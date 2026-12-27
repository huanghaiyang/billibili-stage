import * as THREE from "three";

/** 通用 GLSL 噪声工具（value noise + fbm + hash）。 */
export const NOISE_GLSL = /* glsl */ `
float hash21(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}
float vnoise(vec2 p) {
  vec2 i = floor(p);
  vec2 f = fract(p);
  f = f * f * (3.0 - 2.0 * f);
  float a = hash21(i);
  float b = hash21(i + vec2(1.0, 0.0));
  float c = hash21(i + vec2(0.0, 1.0));
  float d = hash21(i + vec2(1.0, 1.0));
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}
float fbm(vec2 p) {
  float v = 0.0;
  float a = 0.5;
  mat2 rot = mat2(0.80, 0.60, -0.60, 0.80);
  for (int i = 0; i < 5; i++) {
    v += a * vnoise(p);
    p = rot * p * 2.03;
    a *= 0.5;
  }
  return v;
}
`;

/** 最终画面调色：轻微色散 + 暗角 + 胶片颗粒 + 饱和度。运行在 OutputPass 之前（线性空间）。 */
export const GradeShader = {
  name: "BiliStageGrade",
  uniforms: {
    tDiffuse: { value: null as THREE.Texture | null },
    uTime: { value: 0 },
    uVignette: { value: 0.62 },
    uGrain: { value: 0.022 },
    uAberration: { value: 0.0014 },
    uSaturation: { value: 1.07 },
    uDim: { value: 1.0 },
  },
  vertexShader: /* glsl */ `
    varying vec2 vUv;
    void main() {
      vUv = uv;
      gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
    }
  `,
  fragmentShader: /* glsl */ `
    uniform sampler2D tDiffuse;
    uniform float uTime;
    uniform float uVignette;
    uniform float uGrain;
    uniform float uAberration;
    uniform float uSaturation;
    uniform float uDim;
    varying vec2 vUv;
    ${NOISE_GLSL}
    void main() {
      vec2 uv = vUv;
      vec2 c = uv - 0.5;
      float r2 = dot(c, c);
      vec2 dir = c * (uAberration * (0.4 + r2 * 3.0));
      vec3 col;
      col.r = texture2D(tDiffuse, uv + dir).r;
      col.g = texture2D(tDiffuse, uv).g;
      col.b = texture2D(tDiffuse, uv - dir).b;
      float vig = smoothstep(1.02, 0.30, length(c * vec2(1.04, 1.22)));
      col *= mix(1.0, vig, uVignette);
      col *= uDim;
      float luma = dot(col, vec3(0.2126, 0.7152, 0.0722));
      col = mix(vec3(luma), col, uSaturation);
      float grain = (hash21(uv * vec2(1733.0, 977.0) + fract(uTime * 7.31) * vec2(37.0, 91.0)) - 0.5) * uGrain;
      col += grain * (0.35 + 0.65 * (1.0 - luma));
      gl_FragColor = vec4(max(col, 0.0), 1.0);
    }
  `,
};

/** 径向光晕材质（加法混合，用于 TV 背光 / 银幕背后的辉光）。 */
export function makeGlowMaterial(
  colorA: THREE.ColorRepresentation,
  colorB: THREE.ColorRepresentation,
  intensity = 1.0,
  power = 2.2,
): THREE.ShaderMaterial {
  return new THREE.ShaderMaterial({
    uniforms: {
      uColorA: { value: new THREE.Color(colorA) },
      uColorB: { value: new THREE.Color(colorB) },
      uIntensity: { value: intensity },
      uPower: { value: power },
      uTime: { value: 0 },
    },
    vertexShader: /* glsl */ `
      varying vec2 vUv;
      void main() {
        vUv = uv;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
      }
    `,
    fragmentShader: /* glsl */ `
      uniform vec3 uColorA;
      uniform vec3 uColorB;
      uniform float uIntensity;
      uniform float uPower;
      uniform float uTime;
      varying vec2 vUv;
      void main() {
        vec2 p = vUv - 0.5;
        float d = length(p * vec2(1.0, 1.08)) * 2.0;
        float core = pow(max(0.0, 1.0 - d), uPower);
        float halo = pow(max(0.0, 1.0 - d), 1.15) * 0.35;
        float ang = atan(p.y, p.x) / 6.2831853 + 0.5;
        vec3 col = mix(uColorA, uColorB, smoothstep(0.2, 0.8, ang));
        float pulse = 0.86 + 0.14 * sin(uTime * 0.8);
        float alpha = clamp(core + halo, 0.0, 1.0) * uIntensity * pulse;
        gl_FragColor = vec4(col * (0.55 + 0.75 * core), alpha);
      }
    `,
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
    toneMapped: false,
  });
}

/** 柔边圆形粒子贴图（备用的 Sprite 光斑）。 */
export function makeSoftCircleTexture(size = 128): THREE.CanvasTexture {
  const canvas = document.createElement("canvas");
  canvas.width = size;
  canvas.height = size;
  const ctx = canvas.getContext("2d")!;
  const g = ctx.createRadialGradient(size / 2, size / 2, 0, size / 2, size / 2, size / 2);
  g.addColorStop(0, "rgba(255,255,255,1)");
  g.addColorStop(0.35, "rgba(255,255,255,0.55)");
  g.addColorStop(1, "rgba(255,255,255,0)");
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, size, size);
  const tex = new THREE.CanvasTexture(canvas);
  tex.colorSpace = THREE.SRGBColorSpace;
  return tex;
}

/** 释放一棵对象树里的几何体、材质与贴图（共享资源只释放一次）。 */
export function disposeObject(root: THREE.Object3D, keepMaterials = new Set<THREE.Material>(), keepTextures = new Set<THREE.Texture>()) {
  const materials = new Set<THREE.Material>();
  root.traverse((obj) => {
    const mesh = obj as THREE.Mesh;
    if (mesh.geometry) mesh.geometry.dispose();
    const mat = (mesh as any).material as THREE.Material | THREE.Material[] | undefined;
    if (Array.isArray(mat)) mat.forEach((m) => materials.add(m));
    else if (mat) materials.add(mat);
  });
  materials.forEach((m) => {
    if (keepMaterials.has(m)) return;
    const anyMat = m as any;
    for (const key of Object.keys(anyMat)) {
      const val = anyMat[key];
      if (val && val.isTexture && !keepTextures.has(val)) val.dispose();
    }
    m.dispose();
  });
}

/** 简单缓动。 */
export function damp(current: number, target: number, lambda: number, dt: number): number {
  return current + (target - current) * (1 - Math.exp(-lambda * dt));
}

export function lerpAngle(current: number, target: number, t: number): number {
  const diff = ((((target - current + Math.PI) % (Math.PI * 2)) + Math.PI * 2) % (Math.PI * 2)) - Math.PI;
  return current + diff * t;
}

export function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

/** 让 Three.js 的 Uniform 写法更短。 */
export function u(value: any) {
  return { value };
}