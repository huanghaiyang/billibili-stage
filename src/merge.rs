//! DASH 实时混流播放与缓存：为仅提供 DASH 分离音视频流的高清档位（480P 及以上、1080P60、4K、HDR 等）
//! 在后台用 ffmpeg 边下边混为 fragmented MP4（fMP4），同时写入 `<data_dir>/merge/<id>.live.part`：
//!
//! - 前端通过 `GET /api/live/<id>.mp4` 边下边取 fMP4，经 MSE（Media Source Extensions）秒开播放并支持拖动；
//! - ffmpeg 读完后把完整 fMP4 不重新编码地 remux 为带 faststart 的 `<data_dir>/merge/<id>.mp4` 作为缓存，
//!   之后再次打开直接命中 `/api/merged/<id>.mp4`（原生 `<video>` + Range 拖动、秒开）；
//! - 同一 `id`（bvid + cid + qn + 流特征哈希）同时只跑一个任务，重复请求复用同一任务；
//! - 不支持 MSE 的编码（如部分 HEVC/HDR 档位）时，前端仍沿用旧链路轮询 `/api/merge/<id>` 等缓存完成；
//! - 缓存总量超过上限（默认 2 GiB，可用 `BILISTAGE_MERGE_CACHE_MB` 调整）时按最后修改时间淘汰最旧成片；
//! - 启动时清理上次异常退出遗留的 `*.part` / `*.merge.mp4` 中间文件，已完成的成片保留。

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use futures_util::stream::{self, Stream};
use md5::{Digest, Md5};
use tokio::io::AsyncReadExt;
use tokio::process::Command as TokioCommand;

use crate::backend::Backend;
use crate::bili::DownloadStream;
use crate::protocol::MergeProgress;

/// 合流缓存默认上限：2 GiB。
pub const DEFAULT_CACHE_LIMIT_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// ffmpeg 实时混流输出 fMP4 的封装参数：每个关键帧切分 fragment，空 moov 放在开头，便于 MSE 边收边播。
const LIVE_FMP4_FLAGS: &str = "frag_keyframe+empty_moov+default_base_moof";

/// 读取合流缓存上限（字节）：环境变量 `BILISTAGE_MERGE_CACHE_MB` 可覆盖（单位 MiB）。
pub fn merge_cache_limit_bytes() -> u64 {
    std::env::var("BILISTAGE_MERGE_CACHE_MB")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|mb| *mb > 0)
        .map(|mb| mb.saturating_mul(1024 * 1024))
        .unwrap_or(DEFAULT_CACHE_LIMIT_BYTES)
}

/// 合流缓存 id 是否安全：只允许字母、数字、`-`、`_`、`.`，不能包含路径分隔符或 `..`。
pub fn is_safe_merge_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// 生成合流缓存 id：`<bvid>-<cid>-<qn>-<10 位流特征哈希>`。
/// 哈希覆盖音视频编码、体积、码率与时长，视频被重新转码后不会误用旧缓存。
pub fn merge_cache_key(
    bvid: &str,
    cid: u64,
    qn: u32,
    video: &DownloadStream,
    audio: &DownloadStream,
    duration: u32,
) -> String {
    let seed = format!(
        "{}|{}|{}|{}|{}|{}|{}",
        video.codecs, video.size, video.bandwidth, audio.codecs, audio.size, audio.bandwidth, duration
    );
    let mut hasher = Md5::new();
    hasher.update(seed.as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    let safe_bv: String = bvid
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(16)
        .collect();
    let bv = if safe_bv.is_empty() { "bv".to_string() } else { safe_bv };
    format!("{bv}-{cid}-{qn}-{}", &digest[..10])
}

/// 由 DASH 视频/音频编码拼出 MSE `SourceBuffer` 的 MIME 串（RFC 6381）。
/// 例如 `video/mp4; codecs="avc1.64001f,mp4a.40.2"`；视频编码缺失时返回空串（前端回退旧链路）。
pub fn mse_mime_for(video_codecs: &str, audio_codecs: &str) -> String {
    let v = video_codecs.trim().trim_matches('"');
    let a = audio_codecs.trim().trim_matches('"');
    if v.is_empty() {
        return String::new();
    }
    if a.is_empty() {
        format!("video/mp4; codecs=\"{v}\"")
    } else {
        format!("video/mp4; codecs=\"{v},{a}\"")
    }
}

fn is_active_status(status: &str) -> bool {
    matches!(status, "preparing" | "streaming" | "downloading" | "merging")
}

/// 合流播放缓存管理器（挂在 `Backend` 上，全局共享）。
pub struct MergeManager {
    dir: PathBuf,
    jobs: Mutex<HashMap<String, MergeProgress>>,
}

impl MergeManager {
    pub fn new(data_dir: &Path) -> Self {
        let dir = data_dir.join("merge");
        let _ = std::fs::create_dir_all(&dir);
        cleanup_parts(&dir);
        Self {
            dir,
            jobs: Mutex::new(HashMap::new()),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn jobs_lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, MergeProgress>> {
        match self.jobs.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// 安全 id 对应的成片路径（文件存在时才返回）。
    pub fn final_path(&self, id: &str) -> Option<PathBuf> {
        if !is_safe_merge_id(id) {
            return None;
        }
        let path = self.dir.join(format!("{id}.mp4"));
        if path.is_file() { Some(path) } else { None }
    }

    /// 实时混流 fMP4 文件路径（存在时才返回）。
    pub fn live_path(&self, id: &str) -> Option<PathBuf> {
        if !is_safe_merge_id(id) {
            return None;
        }
        let path = self.dir.join(format!("{id}.live.part"));
        if path.is_file() { Some(path) } else { None }
    }

    /// 查询合流任务状态；成片已存在（含上次启动前合流完成）时直接返回 done。
    pub fn status(&self, id: &str) -> Option<MergeProgress> {
        if !is_safe_merge_id(id) {
            return None;
        }
        let in_mem = self.jobs_lock().get(id).cloned();
        if let Some(path) = self.final_path(id) {
            // 成片已落盘，且内存任务不是进行中状态 → 以磁盘文件为准返回 done
            let active = in_mem.as_ref().map(|j| is_active_status(&j.status)).unwrap_or(false);
            if !active {
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                let mut done = in_mem.unwrap_or_default();
                done.id = id.to_string();
                done.status = "done".into();
                done.phase = "合流完成".into();
                done.progress = 1.0;
                done.error.clear();
                done.downloaded = size;
                done.total = size;
                done.speed = 0;
                return Some(done);
            }
        } else if let Some(j) = &in_mem {
            if j.status == "done" {
                // 缓存文件被手动清理
                let mut gone = j.clone();
                gone.status = "error".into();
                gone.phase = "合流失败".into();
                gone.error = "合流缓存文件已被清理，请重新选择清晰度".into();
                gone.speed = 0;
                return Some(gone);
            }
        }
        in_mem
    }

    /// 获取或启动实时混流任务：成片已缓存直接返回 done；流式/封装中复用同一任务；
    /// 失败后再次请求会重新启动 ffmpeg 实时混流。
    ///
    /// `video` / `audio` 的 `urls` 应为本地 `/api/media` 代理地址（ffmpeg 只读取第一个）。
    pub fn get_or_start_live(
        self: &Arc<Self>,
        backend: &Arc<Backend>,
        id: String,
        quality: u32,
        quality_label: String,
        total_hint: u64,
        video: DownloadStream,
        audio: DownloadStream,
    ) -> MergeProgress {
        if let Some(path) = self.final_path(&id) {
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let done = MergeProgress {
                id: id.clone(),
                status: "done".into(),
                phase: "合流完成".into(),
                progress: 1.0,
                error: String::new(),
                quality,
                quality_label: quality_label.clone(),
                downloaded: size,
                total: size,
                speed: 0,
            };
            self.jobs_lock().insert(id, done.clone());
            return done;
        }

        let initial = {
            let mut jobs = self.jobs_lock();
            if let Some(existing) = jobs.get(&id) {
                if is_active_status(&existing.status) {
                    return existing.clone();
                }
            }
            let est = video.size.saturating_add(audio.size);
            let initial = MergeProgress {
                id: id.clone(),
                status: "preparing".into(),
                phase: "准备实时混流…".into(),
                progress: 0.01,
                error: String::new(),
                quality,
                quality_label,
                downloaded: 0,
                total: if est > 0 { est } else { total_hint },
                speed: 0,
            };
            // 立即创建空的 live 文件：前端拿到 live 地址后并行发起 /api/live 请求即可打开等待写入
            let _ = File::create(self.dir.join(format!("{id}.live.part")));
            jobs.insert(id.clone(), initial.clone());
            initial
        };

        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(run_live_job(
                    backend.clone(),
                    self.clone(),
                    id,
                    total_hint,
                    video,
                    audio,
                ));
            }
            Err(_) => {
                let _ = std::fs::remove_file(self.dir.join(format!("{id}.live.part")));
                self.update(&id, |p| {
                    p.status = "error".into();
                    p.phase = "合流失败".into();
                    p.error = "当前没有可用的异步运行时，无法启动实时混流任务".into();
                });
            }
        }
        initial
    }

    fn update<F: FnOnce(&mut MergeProgress)>(&self, id: &str, f: F) {
        if let Some(job) = self.jobs_lock().get_mut(id) {
            f(job);
        }
    }

    /// 超过缓存上限时按最后修改时间淘汰最旧成片（跳过当前成片与进行中的任务）。
    fn prune_cache(&self, keep_id: &str, max_bytes: u64) {
        let active: HashSet<String> = self
            .jobs_lock()
            .iter()
            .filter(|(_, j)| is_active_status(&j.status))
            .map(|(k, _)| k.clone())
            .collect();
        let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
        let mut total = 0u64;
        if let Ok(entries) = std::fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("mp4") {
                    continue;
                }
                let Ok(meta) = entry.metadata() else { continue };
                if !meta.is_file() {
                    continue;
                }
                total = total.saturating_add(meta.len());
                let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                files.push((path, meta.len(), mtime));
            }
        }
        if total <= max_bytes {
            return;
        }
        files.sort_by_key(|(_, _, mtime)| *mtime);
        for (path, size, _) in files {
            if total <= max_bytes {
                break;
            }
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if stem == keep_id || active.contains(stem) {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}

/// 把正在增长的 live fMP4 文件包装成 HTTP 响应流：读到 EOF 时若任务仍在实时流式阶段则轮询等待新数据；
/// 任务进入封装/完成阶段后自然结束；任务失败则向客户端抛错触发前端回退。
pub fn live_stream(
    file: tokio::fs::File,
    mgr: Arc<MergeManager>,
    id: String,
) -> impl Stream<Item = Result<Bytes, std::io::Error>> + Send {
    stream::unfold((file, mgr, id, false), |(mut file, mgr, id, done)| async move {
        if done {
            return None;
        }
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match file.read(&mut buf).await {
                Ok(0) => match mgr.status(&id) {
                    Some(st) if st.status == "preparing" || st.status == "streaming" || st.status == "downloading" => {
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        continue;
                    }
                    Some(st) if st.status == "error" => {
                        let msg = if st.error.is_empty() {
                            "实时混流失败".to_string()
                        } else {
                            st.error
                        };
                        return Some((
                            Err(std::io::Error::other(msg)),
                            (file, mgr, id, true),
                        ));
                    }
                    _ => return None,
                },
                Ok(n) => {
                    return Some((
                        Ok(Bytes::copy_from_slice(&buf[..n])),
                        (file, mgr, id, false),
                    ));
                }
                Err(e) => return Some((Err(e), (file, mgr, id, true))),
            }
        }
    })
}

/// 清理上次异常退出遗留的中间文件；已完成的 `.mp4` 成片保留作为缓存。
fn cleanup_parts(dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".part") || name.ends_with(".merge.mp4") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

async fn run_live_job(
    backend: Arc<Backend>,
    mgr: Arc<MergeManager>,
    id: String,
    total_hint: u64,
    video: DownloadStream,
    audio: DownloadStream,
) {
    match run_live_inner(&backend, &mgr, &id, total_hint, &video, &audio).await {
        Ok(size) => {
            mgr.update(&id, |p| {
                p.status = "done".into();
                p.phase = "合流完成".into();
                p.progress = 1.0;
                p.error.clear();
                p.downloaded = size;
                p.total = size;
                p.speed = 0;
            });
            mgr.prune_cache(&id, merge_cache_limit_bytes());
            // 成片已缓存；live fMP4 仍保留一小段时间，供正在播放/重连中的 MSE 客户端继续从头回放
            let live_path = mgr.dir().join(format!("{id}.live.part"));
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    tokio::time::sleep(Duration::from_secs(45)).await;
                    let _ = tokio::fs::remove_file(live_path).await;
                });
            }
        }
        Err(msg) => {
            let _ = std::fs::remove_file(mgr.dir().join(format!("{id}.live.part")));
            mgr.update(&id, |p| {
                p.status = "error".into();
                p.phase = "合流失败".into();
                p.error = msg;
                p.speed = 0;
            });
        }
    }
}

async fn run_live_inner(
    backend: &Arc<Backend>,
    mgr: &Arc<MergeManager>,
    id: &str,
    total_hint: u64,
    video: &DownloadStream,
    audio: &DownloadStream,
) -> Result<u64, String> {
    let ffmpeg = backend
        .ffmpeg_path()
        .ok_or_else(|| "未检测到 ffmpeg，无法实时混流播放该清晰度".to_string())?;
    let dir = mgr.dir();
    let live_part = dir.join(format!("{id}.live.part"));
    let final_tmp = dir.join(format!("{id}.final.part"));
    let final_path = dir.join(format!("{id}.mp4"));
    let video_url = video
        .urls
        .first()
        .ok_or_else(|| "实时混流缺少视频流地址".to_string())?;
    let audio_url = audio
        .urls
        .first()
        .ok_or_else(|| "实时混流缺少音频流地址".to_string())?;
    let stream_est = video.size.saturating_add(audio.size);
    let est_size = if stream_est > 0 {
        stream_est
    } else {
        total_hint
    };

    let mut cmd = TokioCommand::new(&ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"])
        .arg(video_url)
        .arg("-i")
        .arg(audio_url)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c",
            "copy",
            "-movflags",
            LIVE_FMP4_FLAGS,
            "-f",
            "mp4",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("无法启动 ffmpeg 实时混流：{e}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取 ffmpeg 输出".to_string())?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取 ffmpeg 日志".to_string())?;

    // 后台收集 ffmpeg stderr（只保留末尾一段，用于失败原因提示）
    let stderr_task = tokio::spawn(async move {
        let mut text = String::new();
        let mut buf = [0u8; 2048];
        loop {
            match stderr.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    text.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if text.len() > 2400 {
                        let mut cut = text.len() - 2400;
                        while cut < text.len() && !text.is_char_boundary(cut) {
                            cut += 1;
                        }
                        text.drain(..cut);
                    }
                }
            }
        }
        text
    });

    mgr.update(id, |p| {
        p.status = "streaming".into();
        p.phase = "实时混流缓冲中…".into();
        p.progress = 0.01;
        p.error.clear();
        p.speed = 0;
    });

    let mut file = File::create(&live_part).map_err(|e| format!("无法创建实时混流缓冲文件：{e}"))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut written: u64 = 0;
    let mut last_update = Instant::now();
    let mut last_tick = Instant::now();
    let mut last_bytes: u64 = 0;
    let mut speed: u64 = 0;
    loop {
        let n = match stdout.read(&mut buf).await {
            Ok(n) => n,
            Err(e) => {
                let _ = child.kill().await;
                let _ = file.flush();
                return Err(format!("读取 ffmpeg 实时混流输出失败：{e}"));
            }
        };
        if n == 0 {
            break;
        }
        if let Err(e) = file.write_all(&buf[..n]) {
            let _ = child.kill().await;
            return Err(format!("写入实时混流缓冲文件失败：{e}"));
        }
        written += n as u64;
        if last_update.elapsed() >= Duration::from_millis(150) || written == n as u64 {
            let _ = file.flush();
            let tick_ms = last_tick.elapsed().as_millis();
            if tick_ms >= 120 {
                speed = (((written.saturating_sub(last_bytes)) as f64) * 1000.0 / tick_ms as f64) as u64;
                last_tick = Instant::now();
                last_bytes = written;
            }
            let progress = if est_size > 0 {
                ((written as f64 / est_size as f64) * 0.94).clamp(0.01, 0.94)
            } else {
                0.1
            };
            mgr.update(id, |p| {
                p.status = "streaming".into();
                p.phase = "实时混流传输中…".into();
                p.progress = progress;
                p.downloaded = written;
                if est_size > 0 {
                    p.total = est_size;
                }
                p.speed = speed;
            });
            last_update = Instant::now();
        }
    }
    let _ = file.flush();
    drop(file);
    mgr.update(id, |p| p.speed = 0);

    let status = child
        .wait()
        .await
        .map_err(|e| format!("等待 ffmpeg 退出失败：{e}"))?;
    let err_text = stderr_task.await.unwrap_or_default();
    if !status.success() || written == 0 {
        let detail = err_text.trim();
        return Err(if detail.is_empty() {
            format!(
                "ffmpeg 实时混流失败（退出码 {}）",
                status.code().unwrap_or(-1)
            )
        } else {
            format!("ffmpeg 实时混流失败：{detail}")
        });
    }

    mgr.update(id, |p| {
        p.status = "merging".into();
        p.phase = "封装本地缓存成片…".into();
        p.progress = 0.96;
        p.downloaded = written;
    });
    let ff = ffmpeg.clone();
    let lp = live_part.clone();
    let tmp = final_tmp.clone();
    let finalized = tokio::task::spawn_blocking(move || finalize_fmp4(&ff, &lp, &tmp))
        .await
        .map_err(|e| format!("封装缓存线程异常：{e}"))?;
    if let Err(msg) = finalized {
        let _ = std::fs::remove_file(&final_tmp);
        return Err(msg);
    }
    let _ = std::fs::remove_file(&final_path);
    if let Err(e) = std::fs::rename(&final_tmp, &final_path) {
        let _ = std::fs::remove_file(&final_tmp);
        return Err(format!("保存合流成片失败：{e}"));
    }
    let size = std::fs::metadata(&final_path)
        .map(|m| m.len())
        .unwrap_or(written);
    Ok(size)
}

/// 把完整的 fMP4 不重新编码地 remux 为带 faststart 的普通 MP4，供 `/api/merged` 原生播放与 Range 拖动。
fn finalize_fmp4(ffmpeg: &Path, input: &Path, output: &Path) -> Result<(), String> {
    let out = StdCommand::new(ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(input)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "0:a:0",
            "-c",
            "copy",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
        ])
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("无法启动 ffmpeg 封装缓存：{e}"))?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if detail.is_empty() {
            "封装缓存成片失败".into()
        } else {
            format!("封装缓存成片失败：{detail}")
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        // 临时目录放在项目 .runtime/tmp 下，不向系统盘写临时文件
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".runtime")
            .join("tmp")
            .join(format!("bili-stage-merge-{name}-{nanos}"));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn stream(codecs: &str, size: u64, bandwidth: u64) -> DownloadStream {
        DownloadStream {
            urls: vec!["https://cdn.example/stream".into()],
            size,
            bandwidth,
            codecs: codecs.into(),
        }
    }

    #[test]
    fn merge_ids_are_safe_and_stable() {
        let v = stream("avc1.64001f", 30_000_000, 900_000);
        let a = stream("mp4a.40.2", 2_000_000, 64_000);
        let k1 = merge_cache_key("BV1BybT64E12", 123, 32, &v, &a, 600);
        let k2 = merge_cache_key("BV1BybT64E12", 123, 32, &v, &a, 600);
        assert_eq!(k1, k2);
        assert!(k1.starts_with("BV1BybT64E12-123-32-"));
        assert!(is_safe_merge_id(&k1), "key should be filesystem-safe: {k1}");
        // 编码、体积、清晰度、cid 任一变化都会得到不同缓存键
        let k3 = merge_cache_key("BV1BybT64E12", 123, 32, &stream("hev1.1.6", 30_000_000, 900_000), &a, 600);
        assert_ne!(k1, k3);
        assert_ne!(k1, merge_cache_key("BV1BybT64E12", 123, 80, &v, &a, 600));
        assert_ne!(k1, merge_cache_key("BV1BybT64E12", 124, 32, &v, &a, 600));
        assert_ne!(k1, merge_cache_key("BV1BybT64E12", 123, 32, &v, &a, 601));
        assert!(!is_safe_merge_id(""));
        assert!(!is_safe_merge_id("../evil"));
        assert!(!is_safe_merge_id("a/b"));
        assert!(!is_safe_merge_id("a\\b"));
        assert!(!is_safe_merge_id("a:b"));
    }

    #[test]
    fn mse_mime_builds_codec_list() {
        assert_eq!(
            mse_mime_for("avc1.64001f", "mp4a.40.2"),
            "video/mp4; codecs=\"avc1.64001f,mp4a.40.2\""
        );
        assert_eq!(
            mse_mime_for("hev1.1.6.L120.90", ""),
            "video/mp4; codecs=\"hev1.1.6.L120.90\""
        );
        assert_eq!(mse_mime_for("", "mp4a.40.2"), "");
    }

    #[test]
    fn manager_reuses_done_cache_and_rejects_bad_ids() {
        let dir = tmp_dir("cache");
        let mgr = MergeManager::new(&dir);
        let id = "BV1test-1-32-0123456789";
        assert!(mgr.final_path(id).is_none());
        assert!(mgr.status(id).is_none());
        let final_path = mgr.dir().join(format!("{id}.mp4"));
        std::fs::write(&final_path, b"fake-mp4-bytes").unwrap();

        // 重启后（内存中无任务记录）也能从磁盘直接识别已完成的成片
        let mgr2 = MergeManager::new(&dir);
        let done = mgr2.status(id).expect("cached merge should be done");
        assert_eq!(done.status, "done");
        assert_eq!(done.progress, 1.0);
        assert_eq!(done.downloaded, 14);
        assert_eq!(done.total, 14);
        assert_eq!(mgr2.final_path(id).unwrap(), final_path);

        // 非法 id 不能探测目录外文件
        assert!(mgr2.final_path("../secret").is_none());
        assert!(mgr2.status("..").is_none());
        assert!(mgr2.final_path("nested/file").is_none());
        assert!(mgr2.live_path("../secret").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_cleans_only_leftover_parts() {
        let dir = tmp_dir("cleanup");
        let keep = dir.join("merge").join("ok-1-32-abcdef.mp4");
        std::fs::create_dir_all(keep.parent().unwrap()).unwrap();
        std::fs::write(&keep, b"done").unwrap();
        std::fs::write(dir.join("merge").join("x.video.part"), b"part").unwrap();
        std::fs::write(dir.join("merge").join("x.live.part"), b"part").unwrap();
        std::fs::write(dir.join("merge").join("x.merge.mp4"), b"part").unwrap();
        let mgr = MergeManager::new(&dir);
        assert!(mgr.dir().join("x.video.part").exists() == false);
        assert!(mgr.dir().join("x.live.part").exists() == false);
        assert!(mgr.dir().join("x.merge.mp4").exists() == false);
        assert!(keep.exists(), "completed cache must be kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manager_reports_streaming_status_and_live_path() {
        let dir = tmp_dir("state");
        let mgr = MergeManager::new(&dir);
        let id = "BV1x-1-32-0123456789";
        std::fs::write(mgr.dir().join(format!("{id}.live.part")), b"fmp4").unwrap();
        assert!(mgr.live_path(id).is_some());
        // 模拟进行中的任务记录
        mgr.jobs_lock().insert(
            id.into(),
            MergeProgress {
                id: id.into(),
                status: "streaming".into(),
                phase: "实时混流传输中…".into(),
                progress: 0.4,
                quality: 32,
                quality_label: "清晰 480P".into(),
                ..Default::default()
            },
        );
        let st = mgr.status(id).unwrap();
        assert_eq!(st.status, "streaming");
        assert_eq!(st.progress, 0.4);
        assert!(is_active_status("streaming"));
        // 进行中任务没有成片，final_path 为空；status 原样返回进度
        assert!(mgr.final_path(id).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_stream_tails_growing_file_until_done() {
        use futures_util::StreamExt;

        let dir = tmp_dir("tail");
        let mgr = Arc::new(MergeManager::new(&dir));
        let id = "BV1tail-1-32-0123456789".to_string();
        let live = mgr.dir().join(format!("{id}.live.part"));
        let writer = live.clone();
        std::fs::write(&live, b"").unwrap();
        mgr.jobs_lock().insert(
            id.clone(),
            MergeProgress {
                id: id.clone(),
                status: "streaming".into(),
                phase: "实时混流传输中…".into(),
                progress: 0.2,
                quality: 32,
                quality_label: "清晰 480P".into(),
                ..Default::default()
            },
        );

        let producer = {
            let mgr = mgr.clone();
            let id = id.clone();
            tokio::spawn(async move {
                let mut f = std::fs::OpenOptions::new().append(true).open(&writer).unwrap();
                f.write_all(b"hello-").unwrap();
                f.flush().unwrap();
                tokio::time::sleep(Duration::from_millis(80)).await;
                f.write_all(b"world").unwrap();
                f.flush().unwrap();
                drop(f);
                mgr.jobs_lock().get_mut(&id).unwrap().status = "merging".into();
            })
        };

        let file = tokio::fs::File::open(&live).await.unwrap();
        let stream = live_stream(file, mgr.clone(), id.clone());
        tokio::pin!(stream);
        let mut got = Vec::new();
        while let Some(item) = stream.next().await {
            let chunk = item.expect("live stream should not error");
            got.extend_from_slice(&chunk);
        }
        producer.await.unwrap();
        assert_eq!(String::from_utf8_lossy(&got), "hello-world");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_stream_surfaces_task_error() {
        use futures_util::StreamExt;

        let dir = tmp_dir("tailerr");
        let mgr = Arc::new(MergeManager::new(&dir));
        let id = "BV1err-1-32-0123456789".to_string();
        let live = mgr.dir().join(format!("{id}.live.part"));
        std::fs::write(&live, b"partial").unwrap();
        mgr.jobs_lock().insert(
            id.clone(),
            MergeProgress {
                id: id.clone(),
                status: "error".into(),
                phase: "合流失败".into(),
                error: "模拟 ffmpeg 失败".into(),
                ..Default::default()
            },
        );
        let file = tokio::fs::File::open(&live).await.unwrap();
        let stream = live_stream(file, mgr.clone(), id.clone());
        tokio::pin!(stream);
        let first = stream.next().await.expect("first item");
        assert!(first.is_ok());
        let second = stream.next().await.expect("second item");
        assert!(second.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}