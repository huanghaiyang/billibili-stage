import { StageApp } from "./app";

async function boot() {
  const app = new StageApp();
  (window as any).__BILISTAGE__ = app;
  try {
    await app.start();
  } catch (err) {
    console.error("[BiliStage] 启动失败", err);
    const host = document.getElementById("overlay") || document.body;
    const box = document.createElement("div");
    box.style.cssText =
      "position:fixed;left:50%;top:50%;transform:translate(-50%,-50%);z-index:9999;max-width:520px;padding:22px 26px;border-radius:18px;background:rgba(12,14,24,.94);border:1px solid rgba(255,255,255,.14);color:#e8ecff;font:14px/1.7 'Microsoft YaHei UI',system-ui,sans-serif;text-align:center;box-shadow:0 24px 80px rgba(0,0,0,.6)";
    box.innerHTML = `<div style="font-size:16px;font-weight:700;color:#FB7299;margin-bottom:8px">BiliStage 舞台启动失败</div><div style="opacity:.78;word-break:break-word">${String(
      err instanceof Error ? err.message : err,
    ).replace(/[<>&]/g, (c) => ({ "<": "&lt;", ">": "&gt;", "&": "&amp;" })[c] as string)}</div><div style="opacity:.5;margin-top:10px;font-size:12px">请确认本地后端已启动（http://127.0.0.1:${location.port || "80"}），或重启 BiliStage。</div>`;
    host.appendChild(box);
  }
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", () => void boot());
} else {
  void boot();
}