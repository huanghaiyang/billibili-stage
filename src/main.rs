#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bili_stage::app::{BiliApp, Msg};
use bili_stage::backend::{Backend, UiEvent};
use bili_stage::protocol::category_info;
use bili_stage::stage::{APP_TITLE, STAGE_TITLE};
use bili_stage::stage_host::{StageConfig, run_stage_host};
use bili_stage::ui::bili_theme;
use bili_stage::{server, util};

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--stage-host") {
        if let Err(e) = run_stage_host_from_args(&args) {
            eprintln!("[stage-host] 启动失败: {e:#}");
            let _ = write_boot_log(&format!("stage-host 启动失败: {e:#}"));
            std::process::exit(1);
        }
        return;
    }

    let data_dir = util::resolve_data_dir();
    prepare_runtime_dirs(&data_dir);

    if args.iter().any(|a| a == "--web") {
        run_web_mode(&args, data_dir);
        return;
    }

    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("BiliStage 哔哩星幕 —— Rust + CPUI + Vite + Three.js 的 Bilibili 客户端");
        println!("用法：");
        println!("  bili-stage                 启动桌面客户端（CPUI 原生壳 + 3D 舞台）");
        println!("  bili-stage --web [--port N] 只启动本地服务（浏览器访问 3D 网页版）");
        println!("  bili-stage --stage-host ... 内部使用：3D 舞台 WebView2 宿主子进程");
        return;
    }

    if let Err(e) = run_gui(data_dir) {
        eprintln!("[bili-stage] 启动失败: {e:#}");
        let _ = write_boot_log(&format!("GUI 启动失败: {e:#}"));
        std::process::exit(1);
    }
}

fn prepare_runtime_dirs(data_dir: &std::path::Path) -> PathBuf {
    let runtime = util::runtime_dir(data_dir);
    let tmp = runtime.join("tmp");
    let logs = runtime.join("logs");
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::create_dir_all(&tmp);
    let _ = std::fs::create_dir_all(&logs);
    // 全程不向 C 盘临时目录写文件：把 TEMP/TMP 指到项目运行目录
    unsafe {
        std::env::set_var("TEMP", &tmp);
        std::env::set_var("TMP", &tmp);
    }
    runtime
}

fn write_boot_log(message: &str) -> std::io::Result<()> {
    let data_dir = util::resolve_data_dir();
    let runtime = util::runtime_dir(&data_dir);
    let logs = runtime.join("logs");
    std::fs::create_dir_all(&logs)?;
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(logs.join("app.log"))?;
    writeln!(f, "[{}] {message}", util::now_ts())
}

fn run_stage_host_from_args(args: &[String]) -> anyhow::Result<()> {
    let mut owner = 0isize;
    let mut port = 0u16;
    let mut data_dir: Option<PathBuf> = None;
    let mut title = STAGE_TITLE.to_string();
    let mut devtools = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--owner" if i + 1 < args.len() => {
                owner = args[i + 1].parse().unwrap_or(0);
                i += 1;
            }
            "--port" if i + 1 < args.len() => {
                port = args[i + 1].parse().unwrap_or(0);
                i += 1;
            }
            "--data-dir" if i + 1 < args.len() => {
                data_dir = Some(PathBuf::from(&args[i + 1]));
                i += 1;
            }
            "--title" if i + 1 < args.len() => {
                title = args[i + 1].clone();
                i += 1;
            }
            "--devtools" => devtools = true,
            _ => {}
        }
        i += 1;
    }
    if port == 0 {
        anyhow::bail!("缺少 --port");
    }
    let data_dir = data_dir.unwrap_or_else(util::resolve_data_dir);
    run_stage_host(StageConfig {
        owner,
        port,
        data_dir,
        title,
        devtools,
    })?;
    Ok(())
}

fn pick_port(preferred: Option<u16>) -> u16 {
    if let Some(p) = preferred {
        if std::net::TcpListener::bind(("127.0.0.1", p)).is_ok() {
            return p;
        }
    }
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(17860)
}

fn run_web_mode(args: &[String], data_dir: PathBuf) {
    let mut port = 17860u16;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--port" && i + 1 < args.len() {
            if let Ok(p) = args[i + 1].parse::<u16>() {
                port = p;
            }
            i += 1;
        }
        i += 1;
    }
    let port = pick_port(Some(port));
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("创建运行时失败: {e}");
            return;
        }
    };
    let backend = match Backend::new(data_dir, port) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("初始化后端失败: {e:#}");
            std::process::exit(1);
        }
    };
    rt.block_on(async {
        match server::serve(backend.clone(), &format!("127.0.0.1:{port}")).await {
            Ok((addr, _handle)) => {
                println!("BILISTAGE_URL=http://127.0.0.1:{}", addr.port());
                println!("BILISTAGE_PORT={}", addr.port());
                backend.warmup().await;
                std::future::pending::<()>().await;
            }
            Err(e) => {
                eprintln!("启动本地服务失败: {e:#}");
                std::process::exit(1);
            }
        }
    });
}

fn run_gui(data_dir: PathBuf) -> anyhow::Result<()> {
    let runtime_dir = util::runtime_dir(&data_dir);
    let port = pick_port(None);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("bili-stage-net")
        .enable_all()
        .build()?;
    let backend = Backend::new(data_dir.clone(), port)?;

    let (tx, rx) = mpsc::channel::<Msg>();
    let (ui_tx, mut ui_rx) = tokio::sync::mpsc::channel::<UiEvent>(128);
    backend.set_ui_sender(ui_tx);
    let waker_slot: Arc<Mutex<Option<cpui::Waker>>> = Arc::new(Mutex::new(None));

    let forward_tx = tx.clone();
    let forward_slot = Arc::clone(&waker_slot);
    std::thread::Builder::new()
        .name("bili-stage-ws-bridge".into())
        .spawn(move || {
            while let Some(ev) = ui_rx.blocking_recv() {
                let msg = match ev {
                    UiEvent::Stage(v) => Msg::Stage(v),
                    UiEvent::StageConnected => Msg::StageConnected,
                    UiEvent::StageDisconnected => Msg::StageDisconnected,
                    UiEvent::Downloads(v) => Msg::Downloads(v),
                };
                let _ = forward_tx.send(msg);
                if let Some(w) = forward_slot.lock().ok().and_then(|g| g.clone()) {
                    w.wake();
                }
            }
        })
        .ok();

    let (addr, _server_handle) = rt.block_on(server::serve(
        Arc::clone(&backend),
        &format!("127.0.0.1:{port}"),
    ))?;
    let actual_port = addr.port();
    let warm = Arc::clone(&backend);
    rt.spawn(async move {
        warm.warmup().await;
    });
    let _ = write_boot_log(&format!(
        "启动 BiliStage v{}：服务 http://127.0.0.1:{actual_port}，数据目录 {}",
        env!("CARGO_PKG_VERSION"),
        data_dir.display()
    ));

    let app = BiliApp::new(
        Arc::clone(&backend),
        rt.handle().clone(),
        actual_port,
        tx,
        rx,
        waker_slot,
    );

    let icon = cpui::Bitmap::from_rgba(
        256,
        256,
        include_bytes!("../assets/icon_256.rgba").to_vec(),
    );
    let mut options = cpui::Options::new(APP_TITLE)
        .size(1380.0, 860.0)
        .min_size(1100.0, 700.0)
        .theme(bili_theme());
    if let Some(icon) = icon {
        options = options.icon(icon);
    }

    let _ = runtime_dir;
    let result = cpui::run(options, app);
    rt.shutdown_timeout(Duration::from_millis(600));
    if let Err(e) = result {
        let _ = write_boot_log(&format!("CPUI 事件循环退出异常: {e}"));
        return Err(anyhow::anyhow!("CPUI 事件循环异常：{e}"));
    }
    Ok(())
}

// 保留分类信息引用，方便后续在帮助信息里列出分区
#[allow(dead_code)]
fn _category_names() -> Vec<&'static str> {
    bili_stage::protocol::CATEGORIES
        .iter()
        .map(|c| category_info(c.id).map(|i| i.label).unwrap_or(c.label))
        .collect()
}