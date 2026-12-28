//! 本地视频下载：任务队列、单文件直下、DASH 音视频合流（ffmpeg）、进度推送与持久化。

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use serde_json::json;

use crate::backend::{Backend, UiEvent};
use crate::bili::{DownloadKind, DownloadStream};
use crate::protocol::{
    DownloadJob, DownloadRequest, DownloadsResponse, parse_quality_pref,
};
use crate::util::now_ts;

/// 每个下载任务的状态与取消令牌。
pub struct DownloadState {
    jobs: Mutex<Vec<DownloadJob>>,
    cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
    seq: AtomicU64,
    ffmpeg_cache: Mutex<Option<Option<PathBuf>>>,
    last_push: Mutex<Option<Instant>>,
    data_dir: PathBuf,
}

pub fn is_active_status(status: &str) -> bool {
    matches!(status, "queued" | "resolving" | "downloading" | "merging")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl DownloadState {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("downloads.json");
        let mut jobs: Vec<DownloadJob> = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<DownloadJob>>(&b).ok())
            .unwrap_or_default();
        // 上次退出时尚未完成的任务：保留已下载的 .part 片段，标记为可重试
        for j in &mut jobs {
            if is_active_status(&j.status) {
                j.status = "error".into();
                j.phase = "已中断".into();
                j.error = "应用上次退出，任务中断，可重试".into();
                j.speed = 0;
            }
        }
        Self {
            jobs: Mutex::new(jobs),
            cancels: Mutex::new(HashMap::new()),
            seq: AtomicU64::new(0),
            ffmpeg_cache: Mutex::new(None),
            last_push: Mutex::new(None),
            data_dir: data_dir.to_path_buf(),
        }
    }

    fn file_path(&self) -> PathBuf {
        self.data_dir.join("downloads.json")
    }

    fn save_snapshot(&self, jobs: &[DownloadJob]) {
        if let Ok(bytes) = serde_json::to_vec_pretty(jobs) {
            let path = self.file_path();
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, &bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    fn save_locked(&self, jobs: &[DownloadJob]) {
        self.save_snapshot(jobs);
    }

    pub fn list(&self) -> Vec<DownloadJob> {
        self.jobs.lock().map(|j| j.clone()).unwrap_or_default()
    }

    pub fn get(&self, id: &str) -> Option<DownloadJob> {
        self.jobs
            .lock()
            .ok()
            .and_then(|jobs| jobs.iter().find(|j| j.id == id).cloned())
    }

    pub fn active_count(&self) -> usize {
        self.jobs
            .lock()
            .map(|jobs| jobs.iter().filter(|j| is_active_status(&j.status)).count())
            .unwrap_or(0)
    }

    pub fn mutate<F: FnOnce(&mut DownloadJob)>(&self, id: &str, f: F) -> Option<DownloadJob> {
        let (updated, snapshot) = {
            let mut jobs = self.jobs.lock().ok()?;
            let job = jobs.iter_mut().find(|j| j.id == id)?;
            f(job);
            job.updated_at = now_ts().max(0) as u64;
            (job.clone(), jobs.clone())
        };
        self.save_snapshot(&snapshot);
        Some(updated)
    }

    fn alloc_id(&self) -> String {
        let n = self.seq.fetch_add(1, Ordering::Relaxed);
        format!("dl-{:x}-{:x}", now_ms(), n)
    }

    fn reset_cancel_token(&self, id: &str) -> Arc<AtomicBool> {
        let token = Arc::new(AtomicBool::new(false));
        if let Ok(mut map) = self.cancels.lock() {
            map.insert(id.to_string(), token.clone());
        }
        token
    }

    fn ensure_cancel_token(&self, id: &str) -> Arc<AtomicBool> {
        if let Ok(mut map) = self.cancels.lock() {
            map.entry(id.to_string())
                .or_insert_with(|| Arc::new(AtomicBool::new(false)))
                .clone()
        } else {
            Arc::new(AtomicBool::new(false))
        }
    }

    pub fn ffmpeg_cached(&self) -> Option<PathBuf> {
        let mut cache = self.ffmpeg_cache.lock().ok()?;
        if let Some(found) = cache.as_ref() {
            return found.clone();
        }
        let found = detect_ffmpeg(&self.data_dir);
        *cache = Some(found.clone());
        found
    }
}

/// 根据设置中的下载目录与默认数据目录，得到最终的下载输出目录。
pub fn resolve_download_dir(configured: &str, data_dir: &Path) -> PathBuf {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        data_dir.join("downloads")
    } else {
        PathBuf::from(trimmed)
    }
}

/// 在环境变量、程序目录及祖先目录（含 `ffmpeg-*` 便携包）、PATH 中寻找 ffmpeg。
pub fn detect_ffmpeg(data_dir: &Path) -> Option<PathBuf> {
    if let Ok(raw) = std::env::var("BILISTAGE_FFMPEG") {
        let p = PathBuf::from(raw.trim().trim_matches('"'));
        if p.is_file() {
            return Some(p);
        }
    }
    let exe_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.to_path_buf());
            let mut cur = dir.to_path_buf();
            for _ in 0..5 {
                if let Some(parent) = cur.parent() {
                    roots.push(parent.to_path_buf());
                    cur = parent.to_path_buf();
                } else {
                    break;
                }
            }
        }
    }
    roots.push(data_dir.to_path_buf());
    if let Some(parent) = data_dir.parent() {
        roots.push(parent.to_path_buf());
    }
    for root in &roots {
        for cand in [
            root.join(exe_name),
            root.join("tools").join(exe_name),
            root.join("ffmpeg").join("bin").join(exe_name),
        ] {
            if cand.is_file() {
                return Some(cand);
            }
        }
        // 便携版目录：`ffmpeg-*/bin/ffmpeg.exe` 或 `ffmpeg-*/ffmpeg.exe`
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if !name.starts_with("ffmpeg") {
                    continue;
                }
                let dir = entry.path();
                if !dir.is_dir() {
                    continue;
                }
                for cand in [dir.join("bin").join(exe_name), dir.join(exe_name)] {
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
    }
    // PATH
    if let Ok(paths) = std::env::var("PATH") {
        for part in std::env::split_paths(&paths) {
            let cand = part.join(exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// 清洗文件名中的 Windows 非法字符并限制长度。
pub fn sanitize_filename(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let compact = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = compact.trim_matches(|c| c == '.' || c == ' ');
    if trimmed.is_empty() {
        "video".into()
    } else {
        trimmed.chars().take(80).collect()
    }
}

/// 若目标文件已存在，自动追加 ` (2)`、` (3)`… 避免覆盖已有下载。
pub fn unique_output_path(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{base}.{ext}"));
    if !first.exists() {
        return first;
    }
    for n in 2..10_000 {
        let cand = dir.join(format!("{base} ({n}).{ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    dir.join(format!("{base}-{}.{ext}", now_ms()))
}

fn part_path(final_path: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{}", final_path.display(), suffix))
}

enum TaskError {
    Canceled,
    Failed(String),
}

impl Backend {
    /// 当前下载目录（设置里留空则用 `<data_dir>/downloads`）。
    pub async fn download_dir(&self) -> PathBuf {
        let settings = self.store.settings().await;
        resolve_download_dir(&settings.download_dir, &self.data_dir)
    }

    pub fn ffmpeg_path(&self) -> Option<PathBuf> {
        self.downloads.ffmpeg_cached()
    }

    pub async fn downloads_snapshot(&self) -> DownloadsResponse {
        let dir = self.download_dir().await;
        let items = self.downloads.list();
        let active = items.iter().filter(|j| is_active_status(&j.status)).count();
        DownloadsResponse {
            items,
            dir: dir.to_string_lossy().to_string(),
            ffmpeg: self.ffmpeg_path().is_some(),
            active,
        }
    }

    /// 广播下载快照到舞台 WebSocket 与 CPUI 原生界面（`force=false` 时 300ms 节流）。
    pub async fn push_downloads(self: &Arc<Self>, force: bool) {
        {
            let mut last = match self.downloads.last_push.lock() {
                Ok(l) => l,
                Err(_) => return,
            };
            if !force {
                if let Some(t) = *last {
                    if t.elapsed() < Duration::from_millis(300) {
                        return;
                    }
                }
            }
            *last = Some(Instant::now());
        }
        let snap = self.downloads_snapshot().await;
        self.hub.send(&json!({
            "type": "downloads",
            "items": &snap.items,
            "dir": &snap.dir,
            "ffmpeg": snap.ffmpeg,
            "active": snap.active,
        }));
        self.notify_ui(UiEvent::Downloads(snap));
    }

    /// 创建下载任务并异步启动。相同视频 + 清晰度若已有进行中任务则直接复用。
    pub async fn start_download(
        self: &Arc<Self>,
        req: DownloadRequest,
    ) -> Result<DownloadJob, String> {
        let bvid = req.bvid.trim().to_string();
        if bvid.is_empty() {
            return Err("缺少视频 BV 号".into());
        }
        let raw = req.quality.unwrap_or_default();
        let raw_trim = raw.trim();
        let auto = req.qn.is_none() && (raw_trim.is_empty() || raw_trim.eq_ignore_ascii_case("auto"));
        let qn = if let Some(q) = req.qn {
            if q == 0 { 80 } else { q.min(127) }
        } else {
            match parse_quality_pref(raw_trim) {
                Some(q) => q,
                None => return Err(format!("不支持的清晰度：{raw_trim}")),
            }
        };
        if let Some(existing) = self.downloads.list().into_iter().find(|j| {
            j.bvid == bvid
                && j.cid == req.cid
                && j.auto == auto
                && j.qn == qn
                && is_active_status(&j.status)
        }) {
            return Ok(existing);
        }
        let id = self.downloads.alloc_id();
        let now = now_ts().max(0) as u64;
        let target_dir = self.download_dir().await.to_string_lossy().to_string();
        let job = DownloadJob {
            id: id.clone(),
            dir: target_dir,
            bvid,
            cid: req.cid,
            title: req.title.trim().to_string(),
            author: req.author.trim().to_string(),
            cover: req.cover.trim().to_string(),
            qn,
            status: "queued".into(),
            phase: "排队中".into(),
            auto,
            created_at: now,
            updated_at: now,
            ..Default::default()
        };
        {
            let mut jobs = self.downloads.jobs.lock().map_err(|_| "下载队列不可用")?;
            jobs.insert(0, job.clone());
            self.downloads.save_locked(&jobs);
        }
        self.downloads.reset_cancel_token(&id);
        self.push_downloads(true).await;
        let backend = Arc::clone(self);
        let task_id = id.clone();
        tokio::spawn(async move { run_download(backend, task_id).await });
        Ok(job)
    }

    /// 取消进行中的任务：设置取消令牌，下载循环会在下一检查点停下并保留 `.part` 以便续传。
    pub fn cancel_download(&self, id: &str) -> bool {
        let active = self
            .downloads
            .get(id)
            .map(|j| is_active_status(&j.status))
            .unwrap_or(false);
        if !active {
            return false;
        }
        if let Ok(map) = self.downloads.cancels.lock() {
            if let Some(flag) = map.get(id) {
                flag.store(true, Ordering::SeqCst);
            }
        }
        self.downloads.mutate(id, |j| {
            if j.status != "canceled" {
                j.phase = "正在取消…".into();
            }
        });
        true
    }

    /// 重试失败 / 取消的任务（保留 .part 片段可断点续传）。
    pub async fn retry_download(self: &Arc<Self>, id: &str) -> Result<DownloadJob, String> {
        let job = self.downloads.get(id).ok_or("下载任务不存在")?;
        if is_active_status(&job.status) {
            return Err("任务正在进行中，请先取消".into());
        }
        if job.status == "done" && !job.file_path.is_empty() && Path::new(&job.file_path).is_file() {
            return Err("任务已完成，文件已在本地".into());
        }
        let current_dir = self.download_dir().await.to_string_lossy().to_string();
        let updated = self
            .downloads
            .mutate(id, |j| {
                j.dir = current_dir;
                j.status = "queued".into();
                j.phase = "排队中".into();
                j.error.clear();
                j.speed = 0;
                j.progress = 0.0;
                j.downloaded = 0;
                j.total = 0;
                j.file_name.clear();
                j.file_path.clear();
            })
            .ok_or("下载任务不存在")?;
        self.downloads.reset_cancel_token(id);
        self.push_downloads(true).await;
        let backend = Arc::clone(self);
        let task_id = id.to_string();
        tokio::spawn(async move { run_download(backend, task_id).await });
        Ok(updated)
    }

    /// 删除任务记录；`delete_file=true` 时同时删除任务保存目录内的成片与临时片段。
    /// 允许删除的路径必须位于：任务创建时记录的目录、当前下载目录、或默认下载目录内。
    pub async fn remove_download(&self, id: &str, delete_file: bool) -> Result<(), String> {
        let job = self.downloads.get(id).ok_or("下载任务不存在")?;
        if is_active_status(&job.status) {
            return Err("任务正在进行中，请先取消".into());
        }
        if delete_file && !job.file_path.is_empty() {
            let current = self.download_dir().await;
            let default_dir = self.data_dir.join("downloads");
            let recorded = PathBuf::from(job.dir.trim());
            let path = PathBuf::from(&job.file_path);
            let allowed = path.starts_with(&current)
                || path.starts_with(&default_dir)
                || (!job.dir.trim().is_empty() && path.starts_with(&recorded));
            if allowed {
                if path.is_file() {
                    let _ = std::fs::remove_file(&path);
                }
                if let (Some(parent), Some(name)) = (
                    path.parent(),
                    path.file_name().and_then(|n| n.to_str()),
                ) {
                    for suffix in [".part", ".video.part", ".audio.part", ".merge.mp4"] {
                        let tmp = parent.join(format!("{name}{suffix}"));
                        let _ = std::fs::remove_file(tmp);
                    }
                }
            }
        }
        {
            let mut jobs = self.downloads.jobs.lock().map_err(|_| "下载队列不可用")?;
            jobs.retain(|j| j.id != id);
            self.downloads.save_locked(&jobs);
        }
        if let Ok(mut map) = self.downloads.cancels.lock() {
            map.remove(id);
        }
        Ok(())
    }

    /// 在系统文件管理器中打开下载目录；传入任务 id 且成片存在时自动选中该文件。
    pub async fn reveal_download(&self, id: Option<&str>) -> Result<String, String> {
        let dir = self.download_dir().await;
        let _ = std::fs::create_dir_all(&dir);
        let select = id
            .and_then(|i| self.downloads.get(i))
            .map(|j| PathBuf::from(&j.file_path))
            .filter(|p| p.is_file());
        #[cfg(windows)]
        {
            let mut cmd = Command::new("explorer");
            if let Some(p) = select {
                cmd.arg(format!("/select,{}", p.display()));
            } else {
                cmd.arg(&dir);
            }
            cmd.spawn().map_err(|e| format!("无法打开资源管理器：{e}"))?;
        }
        #[cfg(not(windows))]
        {
            let _ = select;
            let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
            Command::new(opener)
                .arg(&dir)
                .spawn()
                .map_err(|e| format!("无法打开文件管理器：{e}"))?;
        }
        Ok(dir.to_string_lossy().to_string())
    }
}

async fn run_download(backend: Arc<Backend>, id: String) {
    let cancel = backend.downloads.ensure_cancel_token(&id);
    if cancel.load(Ordering::SeqCst) || backend.downloads.get(&id).is_none() {
        finish_canceled(&backend, &id).await;
        return;
    }
    let Some(job) = backend.downloads.get(&id) else {
        return;
    };
    let auto = job.auto;
    let wish_qn = job.qn;
    backend.downloads.mutate(&id, |j| {
        j.status = "resolving".into();
        j.phase = "解析播放地址…".into();
        j.error.clear();
        j.speed = 0;
    });
    backend.push_downloads(true).await;

    // 缺少标题/CID 时按 BV 号补全元数据（列表页/CPUI 直接发起下载时也能得到完整信息）
    let mut job = backend.downloads.get(&id).unwrap_or(job);
    let needs_meta = job.title.trim().is_empty() || job.title == job.bvid || job.cid == 0;
    if needs_meta {
        if let Ok(detail) = backend.video_detail(&job.bvid).await {
            let card = detail.video;
            let cid = detail.cid;
            if let Some(updated) = backend.downloads.mutate(&id, |j| {
                if j.title.trim().is_empty() || j.title == j.bvid {
                    j.title = card.title.clone();
                }
                if j.author.is_empty() {
                    j.author = card.author.clone();
                }
                if j.cover.is_empty() {
                    j.cover = card.pic.clone();
                }
                if j.cid == 0 {
                    j.cid = cid;
                }
            }) {
                job = updated;
            }
        }
    }
    if cancel.load(Ordering::SeqCst) {
        finish_canceled(&backend, &id).await;
        return;
    }

    let ffmpeg = backend.ffmpeg_path();
    let allow_dash = ffmpeg.is_some();
    let plan = match backend
        .bili
        .download_plan(&job.bvid, job.cid, wish_qn, auto, allow_dash)
        .await
    {
        Ok(p) => p,
        Err(e) => {
            fail_job(&backend, &id, &e.to_string()).await;
            return;
        }
    };
    if cancel.load(Ordering::SeqCst) {
        finish_canceled(&backend, &id).await;
        return;
    }

    let dir = if job.dir.trim().is_empty() {
        backend.download_dir().await
    } else {
        PathBuf::from(job.dir.trim())
    };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        fail_job(&backend, &id, &format!("无法创建下载目录 {}：{e}", dir.display())).await;
        return;
    }
    let raw_title = if job.title.trim().is_empty() {
        job.bvid.clone()
    } else {
        job.title.clone()
    };
    let base = format!(
        "{}-{}-{}",
        sanitize_filename(&raw_title),
        job.bvid,
        crate::bili::qn_short(plan.quality)
    );
    let final_path = unique_output_path(&dir, &base, "mp4");
    let file_name = final_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let needs_merge = matches!(plan.kind, DownloadKind::Dash { .. });
    if backend
        .downloads
        .mutate(&id, |j| {
            j.qn = plan.quality;
            j.quality_label = plan.quality_label.clone();
            j.needs_merge = needs_merge;
            j.hdr = plan.hdr;
            j.dolby_vision = plan.dolby_vision;
            j.note = plan.note.clone();
            j.file_name = file_name.clone();
            j.file_path = final_path.to_string_lossy().to_string();
            j.status = "downloading".into();
            j.phase = "准备下载…".into();
            j.error.clear();
        })
        .is_none()
    {
        return;
    }
    backend.push_downloads(true).await;

    let result = match &plan.kind {
        DownloadKind::Single { segments } => {
            download_single(&backend, &id, segments, &final_path, &cancel).await
        }
        DownloadKind::Dash { video, audio } => {
            download_dash(&backend, &id, video, audio, &final_path, ffmpeg.as_deref(), &cancel).await
        }
    };
    match result {
        Ok(()) => finish_done(&backend, &id, &final_path).await,
        Err(TaskError::Canceled) => finish_canceled(&backend, &id).await,
        Err(TaskError::Failed(msg)) => fail_job(&backend, &id, &msg).await,
    }
}

async fn download_single(
    backend: &Arc<Backend>,
    id: &str,
    segments: &[DownloadStream],
    final_path: &Path,
    cancel: &AtomicBool,
) -> Result<(), TaskError> {
    if segments.is_empty() {
        return Err(TaskError::Failed("下载计划中没有可用分段".into()));
    }
    let part = part_path(final_path, ".part");
    if segments.len() == 1 {
        download_stream(backend, id, &segments[0].urls, &part, cancel, "下载视频中…", 0.0, 1.0).await?;
        finish_part(&part, final_path)?;
        return Ok(());
    }
    let n = segments.len();
    let mut parts: Vec<PathBuf> = Vec::new();
    for (i, seg) in segments.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            return Err(TaskError::Canceled);
        }
        let seg_part = part_path(final_path, &format!(".seg{i}.part"));
        let phase = format!("下载分段 {}/{}…", i + 1, n);
        download_stream(
            backend,
            id,
            &seg.urls,
            &seg_part,
            cancel,
            &phase,
            i as f64 / n as f64,
            1.0 / n as f64,
        )
        .await?;
        parts.push(seg_part);
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(TaskError::Canceled);
    }
    update_job(backend, id, "合并分段中…", 0.99, 0, 0);
    backend.push_downloads(true).await;
    {
        let mut out = File::create(&part).map_err(|e| TaskError::Failed(format!("无法创建合并文件：{e}")))?;
        for p in &parts {
            let mut f = File::open(p).map_err(|e| TaskError::Failed(format!("无法读取分段：{e}")))?;
            std::io::copy(&mut f, &mut out).map_err(|e| TaskError::Failed(format!("合并分段失败：{e}")))?;
        }
        let _ = out.flush();
    }
    for p in parts {
        let _ = std::fs::remove_file(p);
    }
    finish_part(&part, final_path)?;
    Ok(())
}

async fn download_dash(
    backend: &Arc<Backend>,
    id: &str,
    video: &DownloadStream,
    audio: &DownloadStream,
    final_path: &Path,
    ffmpeg: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<(), TaskError> {
    let vpart = part_path(final_path, ".video.part");
    let apart = part_path(final_path, ".audio.part");
    download_stream(backend, id, &video.urls, &vpart, cancel, "下载视频流…", 0.0, 0.86).await?;
    if cancel.load(Ordering::SeqCst) {
        return Err(TaskError::Canceled);
    }
    download_stream(backend, id, &audio.urls, &apart, cancel, "下载音频流…", 0.86, 0.11).await?;
    if cancel.load(Ordering::SeqCst) {
        return Err(TaskError::Canceled);
    }
    let Some(ffmpeg) = ffmpeg else {
        return Err(TaskError::Failed(
            "未找到 ffmpeg，无法合流 DASH 音视频；已保留视频流与音频流片段".into(),
        ));
    };
    backend.downloads.mutate(id, |j| {
        j.status = "merging".into();
        j.phase = "音视频合流中…".into();
        j.progress = 0.97;
        j.speed = 0;
    });
    backend.push_downloads(true).await;
    let merge_out = part_path(final_path, ".merge.mp4");
    let ff = ffmpeg.to_path_buf();
    let vv = vpart.clone();
    let aa = apart.clone();
    let oo = merge_out.clone();
    let merged = tokio::task::spawn_blocking(move || run_ffmpeg_merge(&ff, &vv, &aa, &oo)).await;
    match merged {
        Ok(Ok(())) => {}
        Ok(Err(msg)) => return Err(TaskError::Failed(msg)),
        Err(e) => return Err(TaskError::Failed(format!("合流线程异常：{e}"))),
    }
    if cancel.load(Ordering::SeqCst) {
        let _ = std::fs::remove_file(&merge_out);
        return Err(TaskError::Canceled);
    }
    std::fs::rename(&merge_out, final_path)
        .map_err(|e| TaskError::Failed(format!("保存成片失败：{e}")))?;
    let _ = std::fs::remove_file(&vpart);
    let _ = std::fs::remove_file(&apart);
    Ok(())
}

fn finish_part(part: &Path, final_path: &Path) -> Result<(), TaskError> {
    std::fs::rename(part, final_path)
        .map_err(|e| TaskError::Failed(format!("保存成片失败：{e}")))?;
    Ok(())
}

/// 下载单个媒体流到 `part`（支持 Range 断点续传与备用 CDN 自动切换），每 300ms 更新一次进度。
async fn download_stream(
    backend: &Arc<Backend>,
    job_id: &str,
    urls: &[String],
    part: &Path,
    cancel: &AtomicBool,
    phase: &str,
    base_progress: f64,
    span: f64,
) -> Result<(u64, u64), TaskError> {
    if urls.is_empty() {
        return Err(TaskError::Failed("没有可用的下载地址".into()));
    }
    let mut last_err = String::new();
    'urls: for url in urls {
        let mut restart = false;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(TaskError::Canceled);
            }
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
                    Err(e) => {
                        return Err(TaskError::Failed(format!("无法打开临时文件：{e}")));
                    }
                }
            } else {
                match File::create(part) {
                    Ok(f) => f,
                    Err(e) => {
                        return Err(TaskError::Failed(format!("无法创建临时文件：{e}")));
                    }
                }
            };
            let mut done = offset;
            let mut stream = resp.bytes_stream();
            let mut tick = Instant::now();
            let mut tick_bytes = done;
            let mut chunk_failed = false;
            let progress_of = |done: u64| -> f64 {
                if total > 0 {
                    base_progress + span * (done as f64 / total as f64).clamp(0.0, 1.0)
                } else {
                    base_progress
                }
            };
            update_job_with_progress(backend, job_id, phase, progress_of(done), done, total, 0);
            while let Some(item) = stream.next().await {
                if cancel.load(Ordering::SeqCst) {
                    let _ = file.flush();
                    return Err(TaskError::Canceled);
                }
                match item {
                    Ok(chunk) => {
                        if let Err(e) = file.write_all(&chunk) {
                            return Err(TaskError::Failed(format!("写入磁盘失败：{e}")));
                        }
                        done += chunk.len() as u64;
                        if tick.elapsed() >= Duration::from_millis(300) {
                            let ms = tick.elapsed().as_millis().max(1) as f64;
                            let speed = (((done.saturating_sub(tick_bytes)) as f64) * 1000.0 / ms) as u64;
                            tick = Instant::now();
                            tick_bytes = done;
                            let _ = file.flush();
                            update_job_with_progress(
                                backend,
                                job_id,
                                phase,
                                progress_of(done),
                                done,
                                total,
                                speed,
                            );
                            backend.push_downloads(false).await;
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
            let speed = 0;
            update_job_with_progress(backend, job_id, phase, progress_of(done), done, total, speed);
            return Ok((done, total));
        }
    }
    Err(TaskError::Failed(if last_err.is_empty() {
        "下载失败：所有 CDN 地址均不可用".into()
    } else {
        last_err
    }))
}

fn update_job_with_progress(
    backend: &Arc<Backend>,
    job_id: &str,
    phase: &str,
    progress: f64,
    downloaded: u64,
    total: u64,
    speed: u64,
) {
    backend.downloads.mutate(job_id, |j| {
        j.phase = phase.to_string();
        j.progress = if total > 0 {
            progress.clamp(0.0, 0.999)
        } else {
            progress.clamp(0.0, 0.999)
        };
        j.downloaded = downloaded;
        if total > 0 {
            j.total = total;
        }
        j.speed = speed;
    });
}

fn update_job(backend: &Arc<Backend>, job_id: &str, phase: &str, progress: f64, speed: u64, total: u64) {
    backend.downloads.mutate(job_id, |j| {
        j.phase = phase.to_string();
        j.progress = progress.clamp(0.0, 1.0);
        if total > 0 {
            j.total = total;
            j.downloaded = total;
        }
        j.speed = speed;
    });
}

async fn finish_done(backend: &Arc<Backend>, id: &str, final_path: &Path) {
    let file_name = final_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    backend.downloads.mutate(id, |j| {
        j.status = "done".into();
        j.phase = "已完成".into();
        j.progress = 1.0;
        j.speed = 0;
        // 成片（尤其是 DASH 合流后的 MP4）以磁盘上的最终文件大小为准，避免只显示最后一条流的字节数
        if let Ok(meta) = std::fs::metadata(&final_path) {
            let size = meta.len();
            if size > 0 {
                j.downloaded = size;
                j.total = size;
            }
        }
        if j.total == 0 {
            j.total = j.downloaded;
        }
        if j.downloaded == 0 {
            j.downloaded = j.total;
        }
        j.file_name = file_name.clone();
        j.file_path = final_path.to_string_lossy().to_string();
        j.error.clear();
    });
    if let Ok(mut map) = backend.downloads.cancels.lock() {
        map.remove(id);
    }
    backend.push_downloads(true).await;
}

async fn fail_job(backend: &Arc<Backend>, id: &str, msg: &str) {
    backend.downloads.mutate(id, |j| {
        j.status = "error".into();
        j.phase = "下载失败".into();
        j.error = msg.to_string();
        j.speed = 0;
    });
    if let Ok(mut map) = backend.downloads.cancels.lock() {
        map.remove(id);
    }
    backend.push_downloads(true).await;
}

async fn finish_canceled(backend: &Arc<Backend>, id: &str) {
    backend.downloads.mutate(id, |j| {
        j.status = "canceled".into();
        j.phase = "已取消".into();
        j.speed = 0;
    });
    if let Ok(mut map) = backend.downloads.cancels.lock() {
        map.remove(id);
    }
    backend.push_downloads(true).await;
}

/// 调用 ffmpeg 合流 DASH 视频流与音频流：先 `-c copy` 无损封装，失败时退回音频转 AAC 再试一次。
pub(crate) fn run_ffmpeg_merge(ffmpeg: &Path, video: &Path, audio: &Path, out: &Path) -> Result<(), String> {
    let run = |extra: &[&str]| -> Result<std::process::Output, String> {
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(video)
            .arg("-i")
            .arg(audio)
            .args(["-map", "0:v:0", "-map", "1:a:0"])
            .args(extra)
            .args(["-movflags", "+faststart", "-f", "mp4"])
            .arg(out);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        cmd.output().map_err(|e| format!("无法启动 ffmpeg：{e}"))
    };
    let out1 = run(&["-c", "copy"])?;
    let ok1 = out1.status.success()
        && out.is_file()
        && std::fs::metadata(out).map(|m| m.len() > 0).unwrap_or(false);
    if ok1 {
        return Ok(());
    }
    let err1: String = String::from_utf8_lossy(&out1.stderr)
        .trim()
        .chars()
        .take(300)
        .collect();
    let _ = std::fs::remove_file(out);

    let out2 = run(&["-c:v", "copy", "-c:a", "aac", "-b:a", "192k"])?;
    let ok2 = out2.status.success()
        && out.is_file()
        && std::fs::metadata(out).map(|m| m.len() > 0).unwrap_or(false);
    if ok2 {
        return Ok(());
    }
    let err2: String = String::from_utf8_lossy(&out2.stderr)
        .trim()
        .chars()
        .take(300)
        .collect();
    Err(format!(
        "ffmpeg 合流失败：{}",
        if !err2.is_empty() {
            err2
        } else if !err1.is_empty() {
            err1
        } else {
            "未知错误".into()
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bili-stage-dl-{name}-{}", now_ms()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn filenames_are_sanitized_and_unique() {
        assert_eq!(sanitize_filename("A/B:C*D?\"E<F>G|H"), "A B C D E F G H");
        assert_eq!(sanitize_filename("   ...  "), "video");
        assert_eq!(sanitize_filename("标题\t\n带控制符"), "标题 带控制符");
        let dir = tmp_dir("unique");
        let a = unique_output_path(&dir, "标题-BV1-720P", "mp4");
        assert_eq!(a.file_name().unwrap(), "标题-BV1-720P.mp4");
        std::fs::write(&a, b"x").unwrap();
        let b = unique_output_path(&dir, "标题-BV1-720P", "mp4");
        assert_eq!(b.file_name().unwrap(), "标题-BV1-720P (2).mp4");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_dir_defaults_and_override() {
        let data = PathBuf::from("D:\\data");
        assert_eq!(resolve_download_dir("", &data), data.join("downloads"));
        assert_eq!(resolve_download_dir("   ", &data), data.join("downloads"));
        assert_eq!(
            resolve_download_dir("  D:\\Videos\\Bili  ", &data),
            PathBuf::from("D:\\Videos\\Bili")
        );
    }

    #[test]
    fn state_persists_and_interrupts_active_jobs() {
        let dir = tmp_dir("state");
        let mut job = DownloadJob {
            id: "dl-1".into(),
            bvid: "BV1test".into(),
            qn: 64,
            status: "downloading".into(),
            phase: "下载视频中…".into(),
            progress: 0.4,
            downloaded: 400,
            total: 1000,
            auto: true,
            ..Default::default()
        };
        std::fs::write(
            dir.join("downloads.json"),
            serde_json::to_vec(&vec![job.clone()]).unwrap(),
        )
        .unwrap();
        let state = DownloadState::load(&dir);
        let loaded = state.list();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].status, "error");
        assert!(loaded[0].error.contains("中断"));
        assert_eq!(loaded[0].downloaded, 400);
        assert_eq!(state.active_count(), 0);
        // 已完成任务保持原状
        job.id = "dl-2".into();
        job.status = "done".into();
        job.file_path = "D:\\x.mp4".into();
        std::fs::write(
            dir.join("downloads.json"),
            serde_json::to_vec(&vec![job]).unwrap(),
        )
        .unwrap();
        let state2 = DownloadState::load(&dir);
        assert_eq!(state2.get("dl-2").unwrap().status, "done");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_ffmpeg_override_is_detected() {
        let dir = tmp_dir("ffmpeg");
        let fake = dir.join("ffmpeg.exe");
        std::fs::write(&fake, b"fake").unwrap();
        // SAFETY: 测试环境变量只在当前进程内设置，且该用例只验证显式路径优先命中
        unsafe {
            std::env::set_var("BILISTAGE_FFMPEG", &fake);
        }
        let found = detect_ffmpeg(&dir);
        unsafe {
            std::env::remove_var("BILISTAGE_FFMPEG");
        }
        assert_eq!(found.as_deref(), Some(fake.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}