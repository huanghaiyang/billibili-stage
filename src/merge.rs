//! 合流播放缓存：为仅提供 DASH 分离音视频流的高清档位（480P 及以上、1080P60、4K、HDR 等）
//! 在后台下载音视频流并用 ffmpeg 合流为本地 MP4，随后由 `/api/merged/<id>` 以 Range 方式交给放映厅播放。
//!
//! - 同一 `id`（bvid + cid + qn + 流特征哈希）同时只跑一个任务，重复请求复用同一任务并读取进度；
//! - 已完成的成片缓存在 `<data_dir>/merge/<id>.mp4`，下次直接命中；缓存总量超过上限（默认 2 GiB，
//!   可用 `BILISTAGE_MERGE_CACHE_MB` 调整）时按最后修改时间淘汰最旧成片；
//! - 启动时清理上次异常退出遗留的 `*.part` / `*.merge.mp4` 中间文件，已完成的成片保留。

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use futures_util::StreamExt;
use md5::{Digest, Md5};

use crate::backend::Backend;
use crate::bili::DownloadStream;
use crate::download::run_ffmpeg_merge;
use crate::protocol::MergeProgress;

/// 合流缓存默认上限：2 GiB。
pub const DEFAULT_CACHE_LIMIT_BYTES: u64 = 2 * 1024 * 1024 * 1024;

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

fn is_active_status(status: &str) -> bool {
    matches!(status, "preparing" | "downloading" | "merging")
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

    /// 获取或启动合流任务：成片已缓存直接返回 done；进行中复用同一任务；失败后再次请求会从 `.part` 续传重试。
    pub fn get_or_start(
        self: &Arc<Self>,
        backend: &Arc<Backend>,
        id: String,
        quality: u32,
        quality_label: String,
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
            let initial = MergeProgress {
                id: id.clone(),
                status: "preparing".into(),
                phase: "准备合流视频流…".into(),
                progress: 0.01,
                error: String::new(),
                quality,
                quality_label,
                downloaded: 0,
                total: video.size.saturating_add(audio.size),
                speed: 0,
            };
            jobs.insert(id.clone(), initial.clone());
            initial
        };

        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(run_job(
                    backend.clone(),
                    self.clone(),
                    id,
                    video,
                    audio,
                ));
            }
            Err(_) => {
                self.update(&id, |p| {
                    p.status = "error".into();
                    p.phase = "合流失败".into();
                    p.error = "当前没有可用的异步运行时，无法启动合流任务".into();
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

async fn run_job(
    backend: Arc<Backend>,
    mgr: Arc<MergeManager>,
    id: String,
    video: DownloadStream,
    audio: DownloadStream,
) {
    match run_job_inner(&backend, &mgr, &id, &video, &audio).await {
        Ok(final_path) => {
            let size = std::fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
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
        }
        Err(msg) => {
            mgr.update(&id, |p| {
                p.status = "error".into();
                p.phase = "合流失败".into();
                p.error = msg;
                p.speed = 0;
            });
        }
    }
}

async fn run_job_inner(
    backend: &Arc<Backend>,
    mgr: &Arc<MergeManager>,
    id: &str,
    video: &DownloadStream,
    audio: &DownloadStream,
) -> Result<PathBuf, String> {
    let ffmpeg = backend
        .ffmpeg_path()
        .ok_or_else(|| "未检测到 ffmpeg，无法合流播放该清晰度".to_string())?;
    let dir = mgr.dir();
    let vpart = dir.join(format!("{id}.video.part"));
    let apart = dir.join(format!("{id}.audio.part"));
    let merge_out = dir.join(format!("{id}.merge.mp4"));
    let final_path = dir.join(format!("{id}.mp4"));

    mgr.update(id, |p| {
        p.status = "preparing".into();
        p.phase = "准备合流视频流…".into();
        p.progress = 0.02;
    });
    fetch_stream(backend, mgr, id, &video.urls, &vpart, "下载视频流…", 0.0, 0.78).await?;
    fetch_stream(backend, mgr, id, &audio.urls, &apart, "下载音频流…", 0.78, 0.14).await?;

    mgr.update(id, |p| {
        p.status = "merging".into();
        p.phase = "音视频合流中…".into();
        p.progress = 0.94;
        p.speed = 0;
    });
    let ff = ffmpeg.clone();
    let vv = vpart.clone();
    let aa = apart.clone();
    let oo = merge_out.clone();
    let merged = tokio::task::spawn_blocking(move || run_ffmpeg_merge(&ff, &vv, &aa, &oo))
        .await
        .map_err(|e| format!("合流线程异常：{e}"))?;
    if let Err(msg) = merged {
        let _ = std::fs::remove_file(&merge_out);
        return Err(msg);
    }
    let _ = std::fs::remove_file(&final_path);
    if let Err(e) = std::fs::rename(&merge_out, &final_path) {
        let _ = std::fs::remove_file(&merge_out);
        return Err(format!("保存合流成片失败：{e}"));
    }
    let _ = std::fs::remove_file(&vpart);
    let _ = std::fs::remove_file(&apart);
    Ok(final_path)
}

/// 下载单个媒体流到 `part`（支持 `.part` 断点续传与备用 CDN 自动切换），持续更新 `mgr` 中的进度。
async fn fetch_stream(
    backend: &Arc<Backend>,
    mgr: &Arc<MergeManager>,
    id: &str,
    urls: &[String],
    part: &Path,
    phase: &str,
    base_progress: f64,
    span: f64,
) -> Result<(u64, u64), String> {
    if urls.is_empty() {
        return Err(format!("{phase}没有可用的媒体地址"));
    }
    let mut last_err = String::new();
    'urls: for url in urls {
        let mut restart = false;
        loop {
            let offset = if restart {
                0
            } else {
                std::fs::metadata(part).map(|m| m.len()).unwrap_or(0)
            };
            let mut req = backend.bili.media_get(url).await;
            if offset > 0 {
                req = req.header("Range", format!("bytes={offset}-"));
            }
            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    last_err = format!("请求失败：{e}");
                    break;
                }
            };
            let status = resp.status();
            if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && offset > 0 && !restart {
                let _ = std::fs::remove_file(part);
                restart = true;
                continue;
            }
            if !status.is_success() {
                last_err = format!("CDN 返回 HTTP {}", status.as_u16());
                break;
            }
            if offset > 0 && status != reqwest::StatusCode::PARTIAL_CONTENT {
                // CDN 忽略 Range 返回 200：丢弃已下载片段，从头写入
                let _ = std::fs::remove_file(part);
                restart = true;
                continue;
            }
            let mut total = 0u64;
            if status == reqwest::StatusCode::PARTIAL_CONTENT {
                if let Some(cr) = resp
                    .headers()
                    .get("content-range")
                    .and_then(|v| v.to_str().ok())
                {
                    if let Some(t) = cr.rsplit('/').next().and_then(|s| s.trim().parse::<u64>().ok()) {
                        total = t;
                    }
                }
                if total == 0 {
                    if let Some(cl) = resp.content_length() {
                        total = offset + cl;
                    }
                }
            } else if let Some(cl) = resp.content_length() {
                total = cl;
            }
            let mut file = if offset > 0 {
                match OpenOptions::new().append(true).open(part) {
                    Ok(f) => f,
                    Err(e) => return Err(format!("无法打开合流临时文件：{e}")),
                }
            } else {
                match File::create(part) {
                    Ok(f) => f,
                    Err(e) => return Err(format!("无法创建合流临时文件：{e}")),
                }
            };
            let mut done = offset;
            let mut stream = resp.bytes_stream();
            let mut tick = Instant::now();
            let mut tick_bytes = done;
            let mut chunk_failed = false;
            let progress_of = |done: u64| -> f64 {
                if total > 0 {
                    (base_progress + span * (done as f64 / total as f64).clamp(0.0, 1.0)).min(0.93)
                } else {
                    base_progress
                }
            };
            mgr.update(id, |p| {
                p.status = "downloading".into();
                p.phase = phase.to_string();
                p.progress = progress_of(done);
                p.downloaded = done;
                if total > 0 {
                    p.total = total;
                }
            });
            while let Some(item) = stream.next().await {
                match item {
                    Ok(chunk) => {
                        if let Err(e) = file.write_all(&chunk) {
                            return Err(format!("写入合流缓存失败：{e}"));
                        }
                        done += chunk.len() as u64;
                        if tick.elapsed() >= Duration::from_millis(300) {
                            let ms = tick.elapsed().as_millis().max(1) as f64;
                            let speed =
                                (((done.saturating_sub(tick_bytes)) as f64) * 1000.0 / ms) as u64;
                            tick = Instant::now();
                            tick_bytes = done;
                            let _ = file.flush();
                            mgr.update(id, |p| {
                                p.status = "downloading".into();
                                p.phase = phase.to_string();
                                p.progress = progress_of(done);
                                p.downloaded = done;
                                if total > 0 {
                                    p.total = total;
                                }
                                p.speed = speed;
                            });
                        }
                    }
                    Err(e) => {
                        last_err = format!("下载中断：{e}");
                        chunk_failed = true;
                        break;
                    }
                }
            }
            let _ = file.flush();
            drop(file);
            if chunk_failed {
                // 换下一个 CDN 备用地址，从已写入的 .part 处续传
                if restart {
                    break;
                }
                continue 'urls;
            }
            mgr.update(id, |p| {
                p.progress = (base_progress + span).min(0.93);
                p.downloaded = done;
                if total > 0 {
                    p.total = total;
                }
                p.speed = 0;
            });
            return Ok((done, total));
        }
    }
    Err(if last_err.is_empty() {
        "合流媒体下载失败：所有 CDN 地址均不可用".into()
    } else {
        last_err
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("bili-stage-merge-{name}-{nanos}"));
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
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_cleans_only_leftover_parts() {
        let dir = tmp_dir("cleanup");
        let keep = dir.join("merge").join("ok-1-32-abcdef.mp4");
        std::fs::create_dir_all(keep.parent().unwrap()).unwrap();
        std::fs::write(&keep, b"done").unwrap();
        std::fs::write(dir.join("merge").join("x.video.part"), b"part").unwrap();
        std::fs::write(dir.join("merge").join("x.audio.part"), b"part").unwrap();
        std::fs::write(dir.join("merge").join("x.merge.mp4"), b"part").unwrap();
        let mgr = MergeManager::new(&dir);
        assert!(mgr.dir().join("x.video.part").exists() == false);
        assert!(mgr.dir().join("x.audio.part").exists() == false);
        assert!(mgr.dir().join("x.merge.mp4").exists() == false);
        assert!(keep.exists(), "completed cache must be kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manager_starts_job_only_for_active_states() {
        let dir = tmp_dir("state");
        let mgr = MergeManager::new(&dir);
        let id = "BV1x-1-32-0123456789";
        // 模拟进行中的任务记录
        mgr.jobs_lock().insert(
            id.into(),
            MergeProgress {
                id: id.into(),
                status: "downloading".into(),
                phase: "下载视频流…".into(),
                progress: 0.4,
                quality: 32,
                quality_label: "清晰 480P".into(),
                ..Default::default()
            },
        );
        let st = mgr.status(id).unwrap();
        assert_eq!(st.status, "downloading");
        assert_eq!(st.progress, 0.4);
        // 进行中任务没有成片，final_path 为空；status 原样返回进度
        assert!(mgr.final_path(id).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}