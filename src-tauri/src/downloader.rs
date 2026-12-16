use crate::proxy::ProxyController;
use futures_util::StreamExt;
use serde::Serialize;
use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, Serialize)]
pub struct SegmentSnapshot {
    pub label: String,
    pub ip: String,
    pub bytes: u64,
    pub mbps: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadSnapshot {
    pub id: u64,
    pub url: String,
    pub filename: String,
    pub save_path: String,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub speed_mbps: f64,
    pub status: String,
    pub error: Option<String>,
    pub segments: Vec<SegmentSnapshot>,
}

struct SegmentState {
    label: String,
    ip: String,
    bytes: AtomicU64,
    last_bytes: AtomicU64,
}

struct DownloadTask {
    id: u64,
    url: String,
    filename: Mutex<String>,
    save_path: Mutex<String>,
    total_bytes: AtomicU64,
    downloaded_bytes: AtomicU64,
    last_downloaded: AtomicU64,
    last_sample: Mutex<Instant>,
    status: Mutex<String>,
    error: Mutex<Option<String>>,
    cancelled: AtomicBool,
    paused: AtomicBool,
    supports_range: AtomicBool,
    max_streams: AtomicU32,
    final_url: Mutex<String>,
    remaining_ranges: Arc<Mutex<VecDeque<(u64, u64)>>>,
    segments: Mutex<Vec<Arc<SegmentState>>>,
}

pub struct DownloadManager {
    next_id: AtomicU64,
    tasks: Mutex<Vec<Arc<DownloadTask>>>,
}

impl DownloadManager {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            tasks: Mutex::new(Vec::new()),
        }
    }

    pub fn list(&self) -> Vec<DownloadSnapshot> {
        let tasks = self.tasks.lock().unwrap().clone();
        tasks
            .into_iter()
            .rev()
            .map(|t| {
                let mut last_t = t.last_sample.lock().unwrap();
                let dt = last_t.elapsed().as_secs_f64().max(0.2);
                *last_t = Instant::now();

                let dl = t.downloaded_bytes.load(Ordering::Relaxed);
                let prev = t.last_downloaded.swap(dl, Ordering::Relaxed);
                let speed_mbps = if *t.status.lock().unwrap() == "downloading" {
                    ((dl.saturating_sub(prev) as f64 * 8.0) / (dt * 1_000_000.0) * 100.0).round() / 100.0
                } else {
                    0.0
                };

                let segs = t
                    .segments
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|s| {
                        let b = s.bytes.load(Ordering::Relaxed);
                        let pb = s.last_bytes.swap(b, Ordering::Relaxed);
                        let mbps = if *t.status.lock().unwrap() == "downloading" {
                            ((b.saturating_sub(pb) as f64 * 8.0) / (dt * 1_000_000.0) * 100.0).round() / 100.0
                        } else {
                            0.0
                        };
                        SegmentSnapshot {
                            label: s.label.clone(),
                            ip: s.ip.clone(),
                            bytes: b,
                            mbps,
                        }
                    })
                    .collect();

                DownloadSnapshot {
                    id: t.id,
                    url: t.url.clone(),
                    filename: t.filename.lock().unwrap().clone(),
                    save_path: t.save_path.lock().unwrap().clone(),
                    total_bytes: t.total_bytes.load(Ordering::Relaxed),
                    downloaded_bytes: dl,
                    speed_mbps,
                    status: t.status.lock().unwrap().clone(),
                    error: t.error.lock().unwrap().clone(),
                    segments: segs,
                }
            })
            .collect()
    }

    pub fn cancel(&self, id: u64) {
        let tasks = self.tasks.lock().unwrap();
        if let Some(t) = tasks.iter().find(|t| t.id == id) {
            t.cancelled.store(true, Ordering::SeqCst);
            t.paused.store(false, Ordering::SeqCst);
            *t.status.lock().unwrap() = "cancelled".into();
        }
    }

    pub fn pause(&self, id: u64) -> Result<(), String> {
        let tasks = self.tasks.lock().unwrap();
        let t = tasks
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| "Download entry not found.".to_string())?;
        if !t.supports_range.load(Ordering::Relaxed) {
            return Err("Server does not support HTTP Range pause/resume.".into());
        }
        t.paused.store(true, Ordering::SeqCst);
        *t.status.lock().unwrap() = "paused".into();
        Ok(())
    }

    pub fn resume_with_controller(
        &self,
        id: u64,
        interfaces: Vec<(String, String, u32)>,
        controller: Option<Arc<ProxyController>>,
    ) -> Result<(), String> {
        if interfaces.is_empty() {
            return Err("Enable at least one network uplink first.".into());
        }
        let task = {
            let tasks = self.tasks.lock().unwrap();
            tasks
                .iter()
                .find(|t| t.id == id)
                .cloned()
                .ok_or_else(|| "Download entry not found.".to_string())?
        };
        if *task.status.lock().unwrap() != "paused" {
            return Err("Download is not paused.".into());
        }

        let segs: Vec<Arc<SegmentState>> = interfaces
            .iter()
            .map(|(label, ip, _)| {
                Arc::new(SegmentState {
                    label: label.clone(),
                    ip: ip.clone(),
                    bytes: AtomicU64::new(0),
                    last_bytes: AtomicU64::new(0),
                })
            })
            .collect();
        *task.segments.lock().unwrap() = segs;
        task.paused.store(false, Ordering::SeqCst);
        *task.error.lock().unwrap() = None;
        *task.status.lock().unwrap() = "downloading".into();

        let fut = async move {
            if let Err(err) = resume_download_task(task.clone(), interfaces, controller).await {
                if !task.cancelled.load(Ordering::SeqCst) && !task.paused.load(Ordering::SeqCst) {
                    *task.error.lock().unwrap() = Some(err);
                    *task.status.lock().unwrap() = "error".into();
                }
            }
        };
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(fut);
        } else {
            tauri::async_runtime::spawn(fut);
        }
        Ok(())
    }

    pub fn remove(&self, id: u64) {
        let mut tasks = self.tasks.lock().unwrap();
        if let Some(t) = tasks.iter().find(|t| t.id == id) {
            t.cancelled.store(true, Ordering::SeqCst);
        }
        tasks.retain(|t| t.id != id);
    }

    pub fn clear_finished(&self) {
        let mut tasks = self.tasks.lock().unwrap();
        tasks.retain(|t| {
            let st = t.status.lock().unwrap();
            matches!(st.as_str(), "downloading" | "probing" | "paused")
        });
    }

    pub fn url_for(&self, id: u64) -> Option<String> {
        let tasks = self.tasks.lock().unwrap();
        tasks.iter().find(|t| t.id == id).map(|t| t.url.clone())
    }

    pub fn start_with_controller(
        &self,
        url: String,
        save_dir: PathBuf,
        interfaces: Vec<(String, String, u32)>,
        controller: Option<Arc<ProxyController>>,
    ) -> Result<u64, String> {
        self.start_with_streams(url, save_dir, interfaces, controller, 8)
    }

    pub fn start_with_streams(
        &self,
        url: String,
        save_dir: PathBuf,
        interfaces: Vec<(String, String, u32)>,
        controller: Option<Arc<ProxyController>>,
        max_streams: u32,
    ) -> Result<u64, String> {
        if url.trim().is_empty() || (!url.starts_with("http://") && !url.starts_with("https://")) {
            return Err("Enter a valid http:// or https:// URL.".into());
        }
        if interfaces.is_empty() {
            return Err("Enable at least one network uplink first.".into());
        }

        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let initial_name = infer_filename(&url);
        let initial_path = save_dir.join(&initial_name).to_string_lossy().to_string();

        let segs: Vec<Arc<SegmentState>> = interfaces
            .iter()
            .map(|(label, ip, _)| {
                Arc::new(SegmentState {
                    label: label.clone(),
                    ip: ip.clone(),
                    bytes: AtomicU64::new(0),
                    last_bytes: AtomicU64::new(0),
                })
            })
            .collect();

        let task = Arc::new(DownloadTask {
            id,
            url: url.clone(),
            filename: Mutex::new(initial_name),
            save_path: Mutex::new(initial_path),
            total_bytes: AtomicU64::new(0),
            downloaded_bytes: AtomicU64::new(0),
            last_downloaded: AtomicU64::new(0),
            last_sample: Mutex::new(Instant::now()),
            status: Mutex::new("probing".into()),
            error: Mutex::new(None),
            cancelled: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            supports_range: AtomicBool::new(false),
            max_streams: AtomicU32::new(max_streams.clamp(2, 16)),
            final_url: Mutex::new(url.clone()),
            remaining_ranges: Arc::new(Mutex::new(VecDeque::new())),
            segments: Mutex::new(segs),
        });

        self.tasks.lock().unwrap().push(task.clone());

        let ctrl_done = controller.clone();
        let fut = async move {
            match run_download_task(task.clone(), save_dir, interfaces, controller).await {
                Ok(()) => {
                    if *task.status.lock().unwrap() == "done" {
                        if let Some(c) = &ctrl_done {
                            c.record_event("info", format!("Download complete: {}", *task.filename.lock().unwrap()));
                        }
                    }
                }
                Err(err) => {
                    if !task.cancelled.load(Ordering::SeqCst) && !task.paused.load(Ordering::SeqCst) {
                        if let Some(c) = &ctrl_done {
                            c.record_event("warn", format!("Download error ({}): {err}", *task.filename.lock().unwrap()));
                        }
                        *task.error.lock().unwrap() = Some(err);
                        *task.status.lock().unwrap() = "error".into();
                    }
                }
            }
        };
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(fut);
        } else {
            tauri::async_runtime::spawn(fut);
        }

        Ok(id)
    }
}

fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\', ':']).next().unwrap_or(raw);
    let mut clean: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    clean = clean.trim_matches('.').to_string();
    if clean.len() > 180 {
        clean.truncate(180);
        clean = clean.trim_matches('.').to_string();
    }
    let stem_upper = clean
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    let is_win_reserved = matches!(
        stem_upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if clean.is_empty() || clean.chars().all(|c| c == '.') {
        "dualnet_download.bin".into()
    } else if is_win_reserved {
        format!("_{clean}")
    } else {
        clean
    }
}

fn infer_filename(url: &str) -> String {
    let clean = url.split('?').next().unwrap_or(url).split('#').next().unwrap_or(url);
    let seg = clean.rsplit('/').next().unwrap_or("");
    sanitize_filename(seg)
}

async fn run_download_task(
    task: Arc<DownloadTask>,
    save_dir: PathBuf,
    interfaces: Vec<(String, String, u32)>,
    controller: Option<Arc<ProxyController>>,
) -> Result<(), String> {
    let _ = std::fs::create_dir_all(&save_dir);

    let probe_client = reqwest::Client::builder()
        .user_agent("DualNet/2.2")
        .no_proxy()
        .redirect(reqwest::redirect::Policy::limited(8))
        .connect_timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let mut total_bytes: u64 = 0;
    let mut supports_range = false;
    let mut final_url = task.url.clone();
    let mut disp_name: Option<String> = None;

    if let Ok(resp) = probe_client.head(&task.url).send().await {
        final_url = resp.url().to_string();
        if let Some(cd) = resp.headers().get(reqwest::header::CONTENT_DISPOSITION).and_then(|v| v.to_str().ok()) {
            disp_name = parse_content_disposition(cd);
        }
        if let Some(len) = resp.headers().get(reqwest::header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok()) {
            total_bytes = len;
        }
        if resp
            .headers()
            .get(reqwest::header::ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.eq_ignore_ascii_case("bytes"))
            .unwrap_or(false)
        {
            supports_range = true;
        }
    }

    // Fallback Range probe if HEAD didn't reveal size/range support
    if !supports_range || total_bytes == 0 {
        if let Ok(resp) = probe_client
            .get(&final_url)
            .header(reqwest::header::RANGE, "bytes=0-0")
            .send()
            .await
        {
            final_url = resp.url().to_string();
            if disp_name.is_none() {
                if let Some(cd) = resp.headers().get(reqwest::header::CONTENT_DISPOSITION).and_then(|v| v.to_str().ok()) {
                    disp_name = parse_content_disposition(cd);
                }
            }
            if resp.status() == reqwest::StatusCode::PARTIAL_CONTENT {
                supports_range = true;
                if let Some(cr) = resp.headers().get(reqwest::header::CONTENT_RANGE).and_then(|v| v.to_str().ok()) {
                    if let Some(total_str) = cr.rsplit('/').next() {
                        if let Ok(len) = total_str.parse::<u64>() {
                            total_bytes = len;
                        }
                    }
                }
            } else if total_bytes == 0 {
                if let Some(len) = resp.headers().get(reqwest::header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok()) {
                    total_bytes = len;
                }
            }
        }
    }

    let raw_name = disp_name.unwrap_or_else(|| infer_filename(&final_url));
    let (fname, out_path) = unique_output_path(&save_dir, &raw_name);
    *task.filename.lock().unwrap() = fname.clone();
    *task.final_url.lock().unwrap() = final_url.clone();
    task.supports_range.store(supports_range, Ordering::Relaxed);
    *task.save_path.lock().unwrap() = out_path.to_string_lossy().to_string();
    task.total_bytes.store(total_bytes, Ordering::Relaxed);
    *task.status.lock().unwrap() = "downloading".into();
    if let Some(ctrl) = &controller {
        ctrl.record_event("info", format!("Download started: {fname}"));
    }

    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .read(true)
        .truncate(true)
        .open(&out_path)
        .map_err(|e| format!("Failed to open {}: {e}", out_path.display()))?;
    if total_bytes > 0 {
        file.set_len(total_bytes)
            .map_err(|e| format!("Failed to pre-allocate file: {e}"))?;
    }
    let file_arc = Arc::new(Mutex::new(file));

    if !supports_range || total_bytes < 256 * 1024 {
        // Single stream fallback on primary interface
        let seg = task.segments.lock().unwrap()[0].clone();
        let ip: IpAddr = interfaces[0].1.parse().map_err(|_| "Invalid local IP".to_string())?;
        let client = reqwest::Client::builder()
            .user_agent("DualNet/2.2")
            .no_proxy()
            .local_address(ip)
            .redirect(reqwest::redirect::Policy::limited(8))
            .connect_timeout(std::time::Duration::from_secs(12))
            .build()
            .map_err(|e| format!("Client bind failed: {e}"))?;
        let resp = client.get(&final_url).send().await.map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let mut stream = resp.bytes_stream();
        let mut offset: u64 = 0;
        while let Some(chunk) = stream.next().await {
            if task.cancelled.load(Ordering::SeqCst) {
                return Ok(());
            }
            let bytes = chunk.map_err(|e| e.to_string())?;
            write_at(&file_arc, offset, &bytes)?;
            let n = bytes.len() as u64;
            offset += n;
            seg.bytes.fetch_add(n, Ordering::Relaxed);
            task.downloaded_bytes.fetch_add(n, Ordering::Relaxed);
            if let Some(ctrl) = &controller {
                ctrl.record_external_rx(&seg.ip, n);
            }
        }
        *task.status.lock().unwrap() = "done".into();
        return Ok(());
    }

    // Work-stealing range queue across all enabled uplinks (IDM-style multi-stream)
    let total_workers = task.max_streams.load(Ordering::Relaxed).clamp(2, 16) as u64;
    let chunk_size: u64 = (total_bytes / (total_workers * 3)).clamp(256 * 1024, 2 * 1024 * 1024);
    {
        let mut queue = task.remaining_ranges.lock().unwrap();
        queue.clear();
        let mut pos = 0u64;
        while pos < total_bytes {
            let end = (pos + chunk_size - 1).min(total_bytes - 1);
            queue.push_back((pos, end));
            pos = end + 1;
        }
    }

    run_range_workers(task, file_arc, final_url, interfaces, controller).await
}

async fn resume_download_task(
    task: Arc<DownloadTask>,
    interfaces: Vec<(String, String, u32)>,
    controller: Option<Arc<ProxyController>>,
) -> Result<(), String> {
    let out_path = PathBuf::from(task.save_path.lock().unwrap().clone());
    let final_url = task.final_url.lock().unwrap().clone();
    let file = OpenOptions::new()
        .write(true)
        .read(true)
        .open(&out_path)
        .map_err(|e| format!("Failed to reopen {}: {e}", out_path.display()))?;
    let file_arc = Arc::new(Mutex::new(file));
    run_range_workers(task, file_arc, final_url, interfaces, controller).await
}

async fn run_range_workers(
    task: Arc<DownloadTask>,
    file_arc: Arc<Mutex<std::fs::File>>,
    final_url: String,
    interfaces: Vec<(String, String, u32)>,
    controller: Option<Arc<ProxyController>>,
) -> Result<(), String> {
    let queue_arc = task.remaining_ranges.clone();
    let segs_snapshot = task.segments.lock().unwrap().clone();
    let total_streams = task.max_streams.load(Ordering::Relaxed).clamp(2, 16) as usize;
    let weight_sum: u32 = interfaces.iter().map(|(_, _, w)| (*w).max(1)).sum::<u32>().max(1);
    let mut worker_handles = Vec::new();
    for (idx, ((_, ip_str, weight), seg)) in interfaces.iter().zip(segs_snapshot.iter()).enumerate() {
        let Ok(local_ip) = ip_str.parse::<IpAddr>() else {
            continue;
        };
        let share = ((total_streams as f64) * ((*weight).max(1) as f64 / weight_sum as f64)).round() as usize;
        let workers_for_link = if idx == 0 {
            share.max(1)
        } else {
            share.max(1)
        }.min(total_streams);
        for _ in 0..workers_for_link {
            let q = queue_arc.clone();
            let f = file_arc.clone();
            let t = task.clone();
            let s = seg.clone();
            let u = final_url.clone();
            let ctrl_w = controller.clone();
            worker_handles.push(tokio::spawn(async move {
                let client = reqwest::Client::builder()
                    .user_agent("DualNet/2.2")
                    .no_proxy()
                    .local_address(local_ip)
                    .redirect(reqwest::redirect::Policy::limited(8))
                    .connect_timeout(std::time::Duration::from_secs(12))
                    .build()
                    .map_err(|e| e.to_string())?;

                let mut retries = 0u32;
                let mut write_buf: Vec<u8> = Vec::with_capacity(256 * 1024);
                loop {
                    if t.cancelled.load(Ordering::SeqCst) || t.paused.load(Ordering::SeqCst) {
                        return Ok::<(), String>(());
                    }
                    let next_range = { q.lock().unwrap().pop_front() };
                    let Some((start, end)) = next_range else {
                        return Ok(());
                    };
                    let resp = match client
                        .get(&u)
                        .header(reqwest::header::RANGE, format!("bytes={start}-{end}"))
                        .send()
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => {
                            q.lock().unwrap().push_front((start, end));
                            retries += 1;
                            if retries <= 3 {
                                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                                continue;
                            }
                            return Err(e.to_string());
                        }
                    };

                    if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT && !resp.status().is_success() {
                        q.lock().unwrap().push_front((start, end));
                        return Err(format!("HTTP {}", resp.status()));
                    }

                    let mut stream = resp.bytes_stream();
                    let mut offset = start;
                    let mut buf_start = start;
                    write_buf.clear();
                    let mut chunk_err = None;
                    loop {
                        if t.cancelled.load(Ordering::SeqCst) {
                            return Ok(());
                        }
                        if t.paused.load(Ordering::SeqCst) {
                            if !write_buf.is_empty() {
                                write_at(&f, buf_start, &write_buf)?;
                                let wn = write_buf.len() as u64;
                                offset += wn;
                                write_buf.clear();
                            }
                            if offset <= end {
                                q.lock().unwrap().push_front((offset, end));
                            }
                            return Ok(());
                        }
                        match tokio::time::timeout(std::time::Duration::from_secs(12), stream.next()).await {
                            Ok(Some(Ok(bytes))) => {
                                let n = bytes.len() as u64;
                                write_buf.extend_from_slice(&bytes);
                                s.bytes.fetch_add(n, Ordering::Relaxed);
                                t.downloaded_bytes.fetch_add(n, Ordering::Relaxed);
                                if let Some(ctrl) = &ctrl_w {
                                    ctrl.record_external_rx(&s.ip, n);
                                }
                                if write_buf.len() >= 256 * 1024 {
                                    write_at(&f, buf_start, &write_buf)?;
                                    offset += write_buf.len() as u64;
                                    buf_start = offset;
                                    write_buf.clear();
                                }
                            }
                            Ok(Some(Err(e))) => {
                                chunk_err = Some(e.to_string());
                                break;
                            }
                            Ok(None) => break,
                            Err(_) => {
                                chunk_err = Some("Stream stalled (12s timeout)".into());
                                break;
                            }
                        }
                    }
                    if !write_buf.is_empty() {
                        write_at(&f, buf_start, &write_buf)?;
                        offset += write_buf.len() as u64;
                        write_buf.clear();
                    }
                    if let Some(err) = chunk_err {
                        if offset <= end {
                            q.lock().unwrap().push_front((offset, end));
                        }
                        retries += 1;
                        if retries <= 3 {
                            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                            continue;
                        }
                        return Err(err);
                    }
                }
            }));
        }
    }

    let mut first_err: Option<String> = None;
    for h in worker_handles {
        match h.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e.to_string());
                }
            }
        }
    }

    if task.cancelled.load(Ordering::SeqCst) || task.paused.load(Ordering::SeqCst) {
        return Ok(());
    }
    if !queue_arc.lock().unwrap().is_empty() {
        return Err(first_err.unwrap_or_else(|| "Incomplete download".into()));
    }
    *task.status.lock().unwrap() = "done".into();
    Ok(())
}

fn write_at(file: &Arc<Mutex<std::fs::File>>, offset: u64, data: &[u8]) -> Result<(), String> {
    let mut f = file.lock().unwrap();
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    f.write_all(data).map_err(|e| e.to_string())?;
    Ok(())
}

fn parse_content_disposition(header: &str) -> Option<String> {
    for part in header.split(';') {
        let p = part.trim();
        if let Some(rest) = p.strip_prefix("filename=").or_else(|| p.strip_prefix("FILENAME=")) {
            let trimmed = rest.trim_matches('"').trim_matches('\'').trim();
            if !trimmed.is_empty() {
                return Some(sanitize_filename(trimmed));
            }
        }
    }
    None
}

fn unique_output_path(dir: &Path, filename: &str) -> (String, PathBuf) {
    let safe_name = sanitize_filename(filename);
    let candidate = dir.join(&safe_name);
    if !candidate.exists() {
        return (safe_name, candidate);
    }
    let p = Path::new(&safe_name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(&safe_name);
    let ext = p.extension().and_then(|e| e.to_str());
    for i in 1..=999 {
        let next_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({i}).{e}"),
            _ => format!("{stem} ({i})"),
        };
        let next_path = dir.join(&next_name);
        if !next_path.exists() {
            return (next_name, next_path);
        }
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(1000);
    let fallback_name = match ext {
        Some(e) if !e.is_empty() => format!("{stem}_{ts}.{e}"),
        _ => format!("{stem}_{ts}"),
    };
    let fallback_path = dir.join(&fallback_name);
    (fallback_name, fallback_path)
}

pub fn default_download_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|h| Path::new(&h).join("Downloads").join("DualNet"))
        .unwrap_or_else(|| PathBuf::from("Downloads"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn multi_segment_range_download_reassembles_exact_bytes() {
        let payload: Vec<u8> = (0..600_000).map(|i| (i % 251) as u8).collect();
        let payload_arc = Arc::new(payload.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let data = payload_arc.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let Ok(n) = sock.read(&mut buf).await else { return; };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("HEAD ") {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        return;
                    }
                    if let Some(line) = req.lines().find(|l| l.to_ascii_lowercase().starts_with("range:")) {
                        let spec = line.split('=').nth(1).unwrap_or("0-0").trim();
                        let (s, e) = spec.split_once('-').unwrap();
                        let start: usize = s.parse().unwrap();
                        let end: usize = e.parse::<usize>().unwrap().min(data.len() - 1);
                        let slice = &data[start..=end];
                        let hdr = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                            slice.len(), start, end, data.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(slice).await;
                    }
                });
            }
        });

        let tmp_dir = std::env::temp_dir().join(format!("dualnet_dl_test_{}", std::process::id()));
        let mgr = DownloadManager::new();
        let id = mgr
            .start_with_controller(
                format!("http://127.0.0.1:{port}/test_file.bin"),
                tmp_dir.clone(),
                vec![
                    ("UplinkA".into(), "127.0.0.1".into(), 1),
                    ("UplinkB".into(), "127.0.0.1".into(), 1),
                ],
                None,
            )
            .unwrap();

        for _ in 0..50 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let list = mgr.list();
            if list.iter().any(|d| d.id == id && d.status == "done") {
                break;
            }
        }

        let snap = mgr.list().into_iter().find(|d| d.id == id).unwrap();
        assert_eq!(snap.status, "done");
        assert_eq!(snap.downloaded_bytes, payload.len() as u64);
        let written = std::fs::read(tmp_dir.join("test_file.bin")).unwrap();
        assert_eq!(written, payload);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[tokio::test]
    async fn pause_and_resume_completes_download() {
        let payload: Vec<u8> = (0..1_200_000).map(|i| (i % 251) as u8).collect();
        let payload_arc = Arc::new(payload.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let data = payload_arc.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let Ok(n) = sock.read(&mut buf).await else { return; };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("HEAD ") {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        return;
                    }
                    if let Some(line) = req.lines().find(|l| l.to_ascii_lowercase().starts_with("range:")) {
                        let spec = line.split('=').nth(1).unwrap_or("0-0").trim();
                        let (s, e) = spec.split_once('-').unwrap();
                        let start: usize = s.parse().unwrap();
                        let end: usize = e.parse::<usize>().unwrap().min(data.len() - 1);
                        let slice = &data[start..=end];
                        let hdr = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                            slice.len(), start, end, data.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                        let _ = sock.write_all(slice).await;
                    }
                });
            }
        });

        let tmp_dir = std::env::temp_dir().join(format!("dualnet_pr_test_{}", std::process::id()));
        let mgr = DownloadManager::new();
        let ifaces = vec![("UplinkA".into(), "127.0.0.1".into(), 1)];
        let id = mgr
            .start_with_controller(format!("http://127.0.0.1:{port}/paused.bin"), tmp_dir.clone(), ifaces.clone(), None)
            .unwrap();

        for _ in 0..30 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            if mgr.list().iter().any(|d| d.id == id && d.status == "downloading") {
                break;
            }
        }
        mgr.pause(id).unwrap();
        assert_eq!(mgr.list().into_iter().find(|d| d.id == id).unwrap().status, "paused");

        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        mgr.resume_with_controller(id, ifaces, None).unwrap();

        for _ in 0..80 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if mgr.list().iter().any(|d| d.id == id && d.status == "done") {
                break;
            }
        }
        let snap = mgr.list().into_iter().find(|d| d.id == id).unwrap();
        assert_eq!(snap.status, "done");
        assert_eq!(std::fs::read(tmp_dir.join("paused.bin")).unwrap(), payload);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn unique_output_path_avoids_overwrite() {
        let tmp_dir = std::env::temp_dir().join(format!("dualnet_uniq_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let (n1, p1) = unique_output_path(&tmp_dir, "archive.zip");
        assert_eq!(n1, "archive.zip");
        std::fs::write(&p1, b"1").unwrap();

        let (n2, p2) = unique_output_path(&tmp_dir, "archive.zip");
        assert_eq!(n2, "archive (1).zip");
        std::fs::write(&p2, b"2").unwrap();

        let (n3, _) = unique_output_path(&tmp_dir, "archive.zip");
        assert_eq!(n3, "archive (2).zip");
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn sanitize_filename_blocks_traversal_and_reserved_names() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename(".."), "dualnet_download.bin");
        assert_eq!(sanitize_filename("."), "dualnet_download.bin");
        assert_eq!(sanitize_filename("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_filename("nul"), "_nul");
        assert_eq!(
            parse_content_disposition("attachment; filename=\"..\\..\\evil.exe\"").as_deref(),
            Some("evil.exe")
        );
    }
}
