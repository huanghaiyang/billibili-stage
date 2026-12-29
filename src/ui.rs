//! CPUI 原生界面：侧栏、顶栏、播放控制条、发现占位、搜索/收藏/历史/设置页。

use std::sync::Arc;
use std::time::Duration;

use cpui::{
    App, Bitmap, Color, ColorStop, GradientShape, IconName, Key, Rect, Scrollbar, Sizing, Theme, Ui,
};

use crate::app::{BiliApp, Route, ToastTone, ellipsis};
use crate::protocol::{CATEGORIES, DownloadJob, SettingsPatch, VideoCard, category_info};
use crate::stage::{PLAYERBAR_H, SIDEBAR_W, TOPBAR_H};
use crate::util::{format_count, format_duration, format_relative, format_time_f64};

const BG: u32 = 0x070912;
const SIDEBAR: u32 = 0x0A0C18;
const PLAYERBAR: u32 = 0x0B0E1C;
const SURFACE: u32 = 0x101323;
const SURFACE_2: u32 = 0x171B31;
const LINE: u32 = 0x1D2138;
const TEXT: u32 = 0xF4F6FF;
const TEXT_SOFT: u32 = 0xC3C8E0;
const MUTED: u32 = 0x8A90AC;
const PINK: u32 = 0xFB7299;
const CYAN: u32 = 0x22D3EE;
const VIOLET: u32 = 0xA855F7;
const GREEN: u32 = 0x34D399;
const AMBER: u32 = 0xFBBF24;
const RED: u32 = 0xF87171;
const WHITE: u32 = 0xFFFFFF;

fn c(hex: u32) -> Color {
    Color::hex(hex)
}

pub fn bili_theme() -> Theme {
    let mut t = Theme::dark();
    t.background = c(BG);
    t.foreground = c(TEXT);
    t.surface = c(SURFACE);
    t.muted = c(SURFACE_2);
    t.muted_foreground = c(MUTED);
    t.border = c(LINE);
    t.border_strong = c(0x343A5C);
    t.accent = c(PINK);
    t.accent_hover = c(0xFF8FB0);
    t.accent_active = c(0xE85C84);
    t.accent_foreground = c(WHITE);
    t.secondary = c(0x1B2036);
    t.secondary_foreground = c(0xE5E9FF);
    t.ring = c(PINK);
    t.selection = c(0x4A2036);
    t.font_size = 14.0;
    t.font_size_sm = 12.0;
    t.font_size_heading = 20.0;
    t.font_size_title = 24.0;
    t.radius_sm = 8.0;
    t.radius = 10.0;
    t.radius_lg = 14.0;
    t.spacing = 10.0;
    t
}

impl App for BiliApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let waker = ui.waker();
        if let Ok(mut slot) = self.waker_slot.lock() {
            *slot = Some(waker);
        }
        self.drain_messages();
        if !self.started {
            self.started = true;
            self.after_start();
        }
        if let Some(on) = self.pending_fullscreen.take() {
            ui.set_fullscreen(on);
        }
        if matches!(self.route, Route::Explore | Route::Watch) {
            if ui.key_pressed(Key::F11) {
                self.toggle_fullscreen();
            }
        }
        if ui.key_pressed(Key::Escape) {
            if self.confirm_delete_dl.is_some() {
                self.confirm_delete_dl = None;
            } else if self.fullscreen {
                self.set_fullscreen(false);
            } else if self.immersive {
                self.set_immersive(false);
            }
            if let Some(on) = self.pending_fullscreen.take() {
                ui.set_fullscreen(on);
            }
        }
        self.stage.tick();
        self.sync_stage_visibility();
        self.show_toasts(ui);
        self.render(ui);
        ui.request_repaint_after(Duration::from_millis(140));
    }
}

#[derive(Clone, Copy)]
enum RowMode {
    Search,
    Favorite,
    History {
        progress: f64,
        duration: f64,
        watched_at: i64,
    },
}

struct RowResult {
    play: bool,
    secondary: bool,
}

impl BiliApp {
    fn show_toasts(&mut self, ui: &mut Ui<'_>) {
        while let Some((msg, tone)) = self.toast_queue.pop_front() {
            let toast = ui.toast(msg);
            match tone {
                ToastTone::Success => {
                    toast.success();
                }
                ToastTone::Error => {
                    toast.danger();
                }
                ToastTone::Info => {
                    toast.primary();
                }
            }
        }
    }

    pub fn render(&mut self, ui: &mut Ui<'_>) {
        if self.immersive || self.fullscreen {
            self.render_immersive(ui);
            return;
        }
        ui.column().fill().bg(c(BG)).gap(0).children(|ui| {
            ui.row().w_fill().h_fill().gap(0).children(|ui| {
                self.render_sidebar(ui);
                ui.column().w(1).h_fill().bg(c(LINE)).children(|_| {});
                ui.column().w_fill().h_fill().gap(0).children(|ui| {
                    self.render_topbar(ui);
                    ui.column().w_fill().h(1).bg(c(LINE)).children(|_| {});
                    ui.column().w_fill().h_fill().bg(c(BG)).children(|ui| {
                        self.render_page(ui);
                    });
                    ui.column().w_fill().h(1).bg(c(LINE)).children(|_| {});
                    self.render_playerbar(ui);
                });
            });
        });
    }

    fn page_meta(&self) -> (String, String) {
        match self.route {
            Route::Explore => {
                let info = category_info(&self.category)
                    .unwrap_or_else(|| category_info("popular").expect("popular category exists"));
                (
                    "发现 3D".into(),
                    format!("星轨画廊 · {} · {}", info.label, info.blurb),
                )
            }
            Route::Watch => {
                let title = self
                    .now_playing
                    .as_ref()
                    .map(|n| ellipsis(&n.video.title, 30))
                    .unwrap_or_else(|| "尚未选择视频".into());
                ("3D 放映厅".into(), format!("曲面巨幕 · 粒子光场 · {title}"))
            }
            Route::Search => {
                if self.search_keyword.is_empty() {
                    ("搜索".into(), "输入关键词，搜索 B 站视频".into())
                } else {
                    (
                        "搜索".into(),
                        format!("“{}” · 第 {} 页", ellipsis(&self.search_keyword, 22), self.search_page),
                    )
                }
            }
            Route::Favorites => (
                "我的收藏".into(),
                format!("{} 个视频 · 保存在本机，随时回到 3D 放映厅", self.favorites.len()),
            ),
            Route::History => (
                "观看历史".into(),
                format!("{} 条观看记录 · 进度由 3D 放映厅实时回传", self.history.len()),
            ),
            Route::Downloads => {
                let active = self
                    .downloads
                    .items
                    .iter()
                    .filter(|j| matches!(j.status.as_str(), "queued" | "resolving" | "downloading" | "merging"))
                    .count();
                (
                    "下载管理".into(),
                    format!(
                        "{} 个本地下载任务{} · {}",
                        self.downloads.items.len(),
                        if active > 0 { format!(" · {active} 个进行中") } else { String::new() },
                        if self.downloads.ffmpeg { "ffmpeg 已就绪 · 支持 DASH 音视频合流" } else { "未检测到 ffmpeg · 仅单文件直下" }
                    ),
                )
            }
            Route::Settings => ("设置".into(), "账号登录态 · 3D 舞台画质 · 视频与弹幕偏好 · 下载目录 · 关于".into()),
        }
    }

    fn stage_status(&self) -> (&'static str, Color) {
        if self.stage_ready {
            ("3D 舞台在线", c(GREEN))
        } else if self.stage.last_error.is_some() {
            ("3D 舞台离线", c(RED))
        } else {
            ("3D 舞台启动中", c(AMBER))
        }
    }

    // ------------------------------------------------------------------
    // 侧栏
    // ------------------------------------------------------------------

    fn render_sidebar(&mut self, ui: &mut Ui<'_>) {
        self.nav_sel = self.route;
        let cat_before = if self.route == Route::Explore {
            self.category.clone()
        } else {
            String::new()
        };
        self.cat_sel = cat_before.clone();
        let expanded = self.zone_expanded;
        let mut clicked_zone: Option<u32> = None;

        ui.column()
            .w(SIDEBAR_W as i32)
            .h_fill()
            .bg(c(SIDEBAR))
            .gap(0)
            .children(|ui| {
                ui.row()
                    .w_fill()
                    .h(TOPBAR_H as i32)
                    .px(16)
                    .items_center()
                    .gap(10)
                    .children(|ui| {
                        ui.canvas(36.0, 36.0).paint(|p| paint_logo(p, 36.0));
                        ui.column().gap(1).children(|ui| {
                            ui.text("BiliStage").text_size(16.5).font_bold();
                            ui.text("哔哩星幕 · 3D 客户端").text_size(10.5).muted();
                        });
                    });
                ui.column().w_fill().h(1).bg(c(LINE)).children(|_| {});
                ui.scroll()
                    .w_fill()
                    .h_fill()
                    .scrollbar(Scrollbar::Auto)
                    .px(10)
                    .py(10)
                    .children(|ui| {
                        ui.column().w_fill().gap(2).children(|ui| {
                            ui.sidebar_label("探索");
                            ui.sidebar_item(&mut self.nav_sel, Route::Explore, "发现 3D")
                                .icon(IconName::Compass)
                                .badge("星轨");
                            if let Some(np) = &self.now_playing {
                                let badge = if np.playing { "播放中" } else { "已载入" };
                                ui.sidebar_item(&mut self.nav_sel, Route::Watch, "3D 放映厅")
                                    .icon(IconName::PlaySquare)
                                    .badge(badge);
                            } else {
                                ui.sidebar_item(&mut self.nav_sel, Route::Watch, "3D 放映厅")
                                    .icon(IconName::PlaySquare);
                            }
                            ui.sidebar_label("内容分区 · 全部主分区");
                            for info in CATEGORIES {
                                if info.subs.is_empty() {
                                    ui.sidebar_item(&mut self.cat_sel, info.id.to_string(), info.label)
                                        .icon(category_icon(info.icon));
                                    continue;
                                }
                                let is_open = expanded == Some(info.rid);
                                let resp = ui
                                    .sidebar_item(&mut self.cat_sel, info.id.to_string(), info.label)
                                    .icon(category_icon(info.icon))
                                    .badge(if is_open { "收起" } else { "展开" });
                                if resp.clicked() {
                                    clicked_zone = Some(info.rid);
                                }
                                if is_open {
                                    ui.row().w_fill().pl(12).children(|ui| {
                                        ui.column().w_fill().gap(1).children(|ui| {
                                            for s in info.subs {
                                                ui.sidebar_item(&mut self.cat_sel, s.id.to_string(), s.label);
                                            }
                                        });
                                    });
                                }
                            }
                            ui.sidebar_label("我的内容库");
                            ui.sidebar_item(&mut self.nav_sel, Route::Favorites, "我的收藏")
                                .icon(IconName::Heart)
                                .badge(self.favorites.len());
                            ui.sidebar_item(&mut self.nav_sel, Route::History, "观看历史")
                                .icon(IconName::History)
                                .badge(self.history.len());
                            let dl_badge = self.downloads.items.len();
                            {
                                let dl_resp = ui
                                    .sidebar_item(&mut self.nav_sel, Route::Downloads, "下载管理")
                                    .icon(IconName::DownloadLine);
                                if dl_badge > 0 {
                                    dl_resp.badge(dl_badge);
                                }
                            }
                            ui.sidebar_item(&mut self.nav_sel, Route::Settings, "设置")
                                .icon(IconName::Settings);
                        });
                    });
                ui.column().w_fill().h(1).bg(c(LINE)).children(|_| {});
                self.render_stage_status(ui);
            });

        let nav_target = self.nav_sel;
        let cat_after = self.cat_sel.clone();
        if nav_target != self.route {
            self.navigate(nav_target);
        } else if let Some(rid) = clicked_zone {
            let clicked_is_active = CATEGORIES
                .iter()
                .find(|c| c.rid == rid)
                .map(|c| c.id == cat_before)
                .unwrap_or(false);
            if clicked_is_active && expanded == Some(rid) {
                // 再次点击当前主分区：收起二级分区列表
                self.zone_expanded = None;
            } else {
                self.zone_expanded = Some(rid);
                if cat_after != cat_before && !cat_after.is_empty() {
                    self.select_category(&cat_after);
                }
            }
        } else if cat_after != cat_before && !cat_after.is_empty() {
            self.select_category(&cat_after);
        }
    }

    fn render_stage_status(&mut self, ui: &mut Ui<'_>) {
        let (label, dot) = self.stage_status();
        let sub = if self.stage_ready {
            "WebView2 · Vite · Three.js"
        } else if self.stage.last_error.is_some() {
            "连接失败，可重连或使用网页版"
        } else {
            "正在拉起 3D 舞台子进程…"
        };
        let mut reconnect = false;
        ui.column().w_fill().p(12).children(|ui| {
            ui.row()
                .w_fill()
                .p(10)
                .gap(9)
                .items_center()
                .rounded(12)
                .bg(c(SURFACE))
                .children(|ui| {
                    ui.canvas(9.0, 9.0).paint(|p| {
                        p.rounded(Rect::new(0.0, 0.0, 9.0, 9.0), 4.5, dot);
                    });
                    ui.column().w_fill().gap(1).children(|ui| {
                        ui.text(label).text_size(12.5).font_semibold();
                        ui.text(sub).text_size(10.5).muted().truncate();
                    });
                    if !self.stage_ready && ui.button("重连").small().ghost().clicked() {
                        reconnect = true;
                    }
                });
        });
        if reconnect {
            self.relaunch_stage();
        }
    }

    // ------------------------------------------------------------------
    // 顶栏
    // ------------------------------------------------------------------

    fn render_topbar(&mut self, ui: &mut Ui<'_>) {
        let (title, subtitle) = self.page_meta();
        let (status_text, status_dot) = self.stage_status();
        let mut do_search = false;
        let mut do_refresh = false;
        let mut do_immersive = false;
        let mut do_fullscreen = false;
        let on_stage_page = matches!(self.route, Route::Explore | Route::Watch);

        ui.row()
            .w_fill()
            .h(TOPBAR_H as i32)
            .px(22)
            .gap(10)
            .items_center()
            .bg(c(SIDEBAR))
            .children(|ui| {
                ui.column().max_w(250).gap(1).children(|ui| {
                    ui.text(title).text_size(19.0).font_bold().truncate();
                    ui.text(subtitle).text_size(11.5).muted().truncate();
                });
                ui.spacer();
                let submitted = ui
                    .text_input(&mut self.search_input)
                    .placeholder("搜索视频、UP 主、关键词…")
                    .icon(IconName::Search)
                    .w(300.0)
                    .submitted();
                if ui.button("搜索").small().primary().clicked() || submitted {
                    do_search = true;
                }
                ui.row()
                    .h(30)
                    .px(10)
                    .gap(6)
                    .items_center()
                    .rounded(15)
                    .bg(c(SURFACE))
                    .children(|ui| {
                        ui.canvas(7.0, 7.0).paint(|p| {
                            p.rounded(Rect::new(0.0, 0.0, 7.0, 7.0), 3.5, status_dot);
                        });
                        ui.text(status_text).text_size(11.5).muted();
                    });
                if ui
                    .button("刷新")
                    .icon(IconName::Refresh)
                    .small()
                    .outline()
                    .clicked()
                {
                    do_refresh = true;
                }
                if on_stage_page {
                    if ui
                        .button("真全屏")
                        .icon(IconName::Expand)
                        .small()
                        .outline()
                        .tooltip("无边框全屏（F11）· Esc 退出")
                        .clicked()
                    {
                        do_fullscreen = true;
                    }
                    let label = if self.immersive { "退出沉浸" } else { "沉浸 3D" };
                    let icon = if self.immersive { IconName::Shrink } else { IconName::Expand };
                    if ui.button(label).icon(icon).small().primary().clicked() {
                        do_immersive = true;
                    }
                }
            });

        if do_search {
            self.submit_search();
        }
        if do_refresh {
            self.refresh_current();
        }
        if do_immersive {
            let target = !self.immersive;
            self.set_immersive(target);
        }
        if do_fullscreen {
            self.set_fullscreen(true);
        }
    }

    // ------------------------------------------------------------------
    // 主体路由
    // ------------------------------------------------------------------

    fn render_page(&mut self, ui: &mut Ui<'_>) {
        match self.route {
            Route::Explore | Route::Watch => self.render_stage_placeholder(ui),
            Route::Search => self.render_search_page(ui),
            Route::Favorites => self.render_favorites_page(ui),
            Route::History => self.render_history_page(ui),
            Route::Downloads => self.render_downloads_page(ui),
            Route::Settings => self.render_settings_page(ui),
        }
    }

    fn render_stage_placeholder(&mut self, ui: &mut Ui<'_>) {
        if self.stage_ready {
            ui.column().w_fill().h_fill().bg(c(BG)).children(|_| {});
            return;
        }
        let headline = if self.route == Route::Watch {
            "3D 放映厅正在接入"
        } else {
            "3D 星轨画廊正在接入"
        };
        let detail = if let Some(err) = &self.stage.last_error {
            err.clone()
        } else if self.route == Route::Watch {
            "正在载入视频流，搭建曲面巨幕、光柱与粒子光场。".into()
        } else {
            "CPUI 正在拉起 WebView2 3D 舞台，并连接本地 Three.js 场景。".into()
        };
        let mut relaunch = false;
        let mut browser = false;

        ui.column()
            .w_fill()
            .h_fill()
            .justify_center()
            .items_center()
            .gap(14)
            .p(30)
            .children(|ui| {
                ui.canvas(490.0, 240.0).paint(|p| paint_stage_hero(p));
                ui.text(headline).text_size(24.0).font_bold();
                ui.text(detail).text_size(13.0).muted();
                ui.row().gap(10).children(|ui| {
                    if ui
                        .button("重新连接 3D 舞台")
                        .primary()
                        .icon(IconName::Refresh)
                        .clicked()
                    {
                        relaunch = true;
                    }
                    if ui
                        .button("在浏览器打开 3D 网页版")
                        .outline()
                        .icon(IconName::ExternalLink)
                        .clicked()
                    {
                        browser = true;
                    }
                });
                ui.row().gap(8).children(|ui| {
                    for label in [
                        "Three.js 星轨画廊",
                        "Bloom 辉光后处理",
                        "3D 曲面巨幕",
                        "CPUI 原生控制台",
                    ] {
                        ui.row()
                            .px(11)
                            .h(26)
                            .items_center()
                            .rounded(13)
                            .bg(c(SURFACE))
                            .children(|ui| {
                                ui.text(label).text_size(11.5).muted();
                            });
                    }
                });
            });
        if relaunch {
            self.relaunch_stage();
        }
        if browser {
            self.open_web_version();
        }
    }

    fn render_immersive(&mut self, ui: &mut Ui<'_>) {
        let mut exit = false;
        ui.column()
            .fill()
            .bg(c(BG))
            .justify_center()
            .items_center()
            .gap(12)
            .children(|ui| {
                ui.canvas(92.0, 92.0).paint(|p| paint_logo(p, 92.0));
                ui.text("BiliStage 沉浸 3D 视界").text_size(24.0).font_bold();
                ui.text("舞台正在全屏接管；按 F11 / Esc 或画面内的「退出全屏」按钮返回 CPUI 控制台。")
                    .text_size(13.0)
                    .muted();
                if ui.button("退出全屏").outline().icon(IconName::Shrink).clicked() {
                    exit = true;
                }
            });
        if exit {
            self.exit_immersive();
        }
    }

    // ------------------------------------------------------------------
    // 下载管理页
    // ------------------------------------------------------------------

    fn render_downloads_page(&mut self, ui: &mut Ui<'_>) {
        let items = self.downloads.items.clone();
        let dir = self.downloads.dir.clone();
        let ffmpeg = self.downloads.ffmpeg;
        let active = items
            .iter()
            .filter(|j| matches!(j.status.as_str(), "queued" | "resolving" | "downloading" | "merging"))
            .count();
        let mut action: Option<(String, String, bool)> = None; // (op, id, delete_file)

        ui.column().w_fill().h_fill().p(24).gap(14).children(|ui| {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                ui.column().gap(2).children(|ui| {
                    ui.text("下载管理").text_size(22.0).font_bold();
                    ui.text(format!(
                        "{} 个任务{} · 保存目录：{}",
                        items.len(),
                        if active > 0 { format!(" · {active} 个进行中") } else { String::new() },
                        ellipsis(&dir, 56)
                    ))
                    .text_size(12.0)
                    .muted();
                });
                ui.row().gap(6).items_center().children(|ui| {
                    if ffmpeg {
                        pill(ui, "ffmpeg 已就绪 · 支持 DASH 合流", c(GREEN));
                    } else {
                        pill(ui, "未检测到 ffmpeg · 仅单文件直下", c(AMBER));
                    }
                });
                ui.spacer();
                if ui.button("刷新").small().outline().icon(IconName::Refresh).clicked() {
                    self.refresh_downloads();
                }
                if ui.button("打开下载文件夹").small().outline().icon(IconName::FolderOpen).clicked() {
                    self.reveal_download_id(None);
                }
            });

            if items.is_empty() {
                ui.column()
                    .w_fill()
                    .h_fill()
                    .justify_center()
                    .items_center()
                    .gap(12)
                    .children(|ui| {
                        ui.canvas(190.0, 120.0).paint(|p| paint_empty_art(p, 2));
                        ui.text("还没有下载任务").text_size(20.0).font_bold();
                        ui.text("在 3D 放映厅右上角点「下载」选择清晰度；或在播放条点「下载当前视频」按设置里的清晰度偏好创建任务。")
                            .text_size(13.0)
                            .muted();
                        ui.text(if ffmpeg {
                            "DASH 高清档位会自动下载音视频流并用 ffmpeg 合流为单个 MP4。"
                        } else {
                            "当前缺少 ffmpeg：DASH 档位会自动回退为单文件 MP4 直下；把 ffmpeg.exe 放到程序同级目录或设置 BILISTAGE_FFMPEG 即可启用合流。"
                        })
                        .text_size(12.0)
                        .muted();
                        if ui.button("去 3D 星轨画廊看看").primary().icon(IconName::Compass).clicked() {
                            self.navigate(Route::Explore);
                        }
                    });
                return;
            }

            ui.scroll()
                .w_fill()
                .h_fill()
                .scrollbar(Scrollbar::Auto)
                .children(|ui| {
                    ui.column().w_fill().gap(10).pr(8).children(|ui| {
                        for j in &items {
                            if let Some(a) = self.download_row(ui, j) {
                                action = Some(a);
                            }
                        }
                    });
                });
        });

        if let Some((op, id, _delete_file)) = action {
            match op.as_str() {
                "cancel" => self.cancel_download_id(&id),
                "retry" => self.retry_download_id(&id),
                "reveal" => self.reveal_download_id(if id.is_empty() { None } else { Some(&id) }),
                "remove" => self.remove_download_id(&id, false),
                "confirm-del" => self.confirm_delete_dl = Some(id),
                "remove-file" => {
                    self.confirm_delete_dl = None;
                    self.remove_download_id(&id, true);
                }
                _ => {}
            }
        }
    }

    /// 渲染单条下载任务卡片，返回需要执行的操作 `(op, id, delete_file)`。
    fn download_row(&mut self, ui: &mut Ui<'_>, j: &DownloadJob) -> Option<(String, String, bool)> {
        let active = matches!(j.status.as_str(), "queued" | "resolving" | "downloading" | "merging");
        let pct = (j.progress.clamp(0.0, 1.0) * 100.0).round() as i32;
        let status_color = match j.status.as_str() {
            "done" => c(GREEN),
            "error" => c(RED),
            "canceled" => c(MUTED),
            _ => c(CYAN),
        };
        let status_text = match j.status.as_str() {
            "done" => "已完成".to_string(),
            "error" => "下载失败".to_string(),
            "canceled" => "已取消".to_string(),
            _ => {
                if j.phase.is_empty() { "等待中".to_string() } else { j.phase.clone() }
            }
        };
        let mut action: Option<(String, String, bool)> = None;
        let confirm_del = self.confirm_delete_dl.as_deref() == Some(j.id.as_str());

        ui.column().w_fill().gap(8).p(14).rounded(14).bg(c(SURFACE)).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text(ellipsis(if j.title.is_empty() { &j.bvid } else { &j.title }, 46))
                    .text_size(14.5)
                    .font_semibold()
                    .truncate();
                let q_label = if j.quality_label.is_empty() {
                    format!("qn{}", j.qn)
                } else {
                    j.quality_label.clone()
                };
                pill(ui, &q_label, c(CYAN));
                if j.hdr {
                    pill(ui, "HDR", c(AMBER));
                }
                if j.dolby_vision {
                    pill(ui, "杜比视界", c(VIOLET));
                }
                if j.needs_merge {
                    pill(ui, "DASH 合流", c(PINK));
                }
                if j.auto {
                    pill(ui, "自动", c(MUTED));
                }
                ui.spacer();
                pill(ui, &format!("{}%", if j.status == "done" { 100 } else { pct }), status_color);
            });

            let mut meta = format!("{} · {}", j.bvid, if j.author.is_empty() { "未知 UP" } else { &j.author });
            if !active && j.status != "done" {
                meta.push_str(&format!(" · {status_text}"));
            } else if active {
                meta.push_str(&format!(" · {status_text}"));
            }
            if j.total > 0 {
                meta.push_str(&format!(" · {} / {}", format_bytes(j.downloaded), format_bytes(j.total)));
            } else if j.downloaded > 0 {
                meta.push_str(&format!(" · {}", format_bytes(j.downloaded)));
            }
            if active && j.speed > 0 {
                meta.push_str(&format!(" · {}", format_speed(j.speed)));
            }
            ui.text(meta).text_size(11.5).muted().truncate();

            let frac = if j.status == "done" { 1.0 } else { j.progress.clamp(0.0, 1.0) as f32 };
            let bar_color = match j.status.as_str() {
                "done" => c(GREEN),
                "error" => c(RED),
                _ => c(PINK),
            };
            ui.canvas(Sizing::FILL, 5.0).paint(|p| {
                let (w, h) = p.size();
                p.rounded(Rect::new(0.0, 0.0, w, h), h * 0.5, c(0x252A47));
                if frac > 0.0 {
                    p.rounded(Rect::new(0.0, 0.0, (w * frac).max(h), h), h * 0.5, bar_color);
                }
            });

            if !j.error.is_empty() {
                ui.text(ellipsis(&j.error, 110)).text_size(11.5).text_color(c(RED));
            }
            if !j.note.is_empty() {
                ui.text(ellipsis(&j.note, 110)).text_size(11.5).muted();
            }
            if j.status == "done" && !j.file_name.is_empty() {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text("成片文件").text_size(11.5).muted();
                    ui.text(ellipsis(&j.file_name, 70))
                        .text_size(11.5)
                        .text_color(c(TEXT_SOFT))
                        .truncate();
                });
            }

            ui.row().w_fill().gap(8).items_center().children(|ui| {
                if active {
                    if ui.button("取消下载").small().outline().icon(IconName::Close).clicked() {
                        action = Some(("cancel".into(), j.id.clone(), false));
                    }
                } else if j.status == "error" || j.status == "canceled" {
                    if ui.button("重试").small().primary().icon(IconName::Refresh).clicked() {
                        action = Some(("retry".into(), j.id.clone(), false));
                    }
                }
                if j.status == "done" && ui.button("打开位置").small().primary().icon(IconName::FolderOpen).clicked() {
                    action = Some(("reveal".into(), j.id.clone(), false));
                }
                if !active {
                    if ui.button("移除记录").small().ghost().clicked() {
                        action = Some(("remove".into(), j.id.clone(), false));
                    }
                    if j.status == "done" {
                        let label = if confirm_del { "再次点击确认删除文件" } else { "删除本地文件" };
                        if ui.button(label).small().outline().icon(IconName::Trash).clicked() {
                            let op = if confirm_del { "remove-file" } else { "confirm-del" };
                            action = Some((op.into(), j.id.clone(), confirm_del));
                        }
                    }
                }
            });
        });
        action
    }

    // ------------------------------------------------------------------
    // 列表页
    // ------------------------------------------------------------------

    fn render_search_page(&mut self, ui: &mut Ui<'_>) {
        let keyword = self.search_keyword.clone();
        let mut retry = false;
        let mut goto_page: Option<u32> = None;
        let mut quick: Option<&'static str> = None;

        ui.column().w_fill().h_fill().p(24).gap(14).children(|ui| {
            if keyword.is_empty() {
                ui.column()
                    .w_fill()
                    .h_fill()
                    .justify_center()
                    .items_center()
                    .gap(14)
                    .children(|ui| {
                        ui.canvas(210.0, 128.0).paint(|p| paint_search_art(p));
                        ui.text("搜索整个 B 站").text_size(22.0).font_bold();
                        ui.text("在顶栏输入关键词后回车，搜索结果会以 CPUI 原生列表呈现，点击即可进入 3D 放映厅。")
                            .text_size(13.0)
                            .muted();
                        ui.row().gap(8).children(|ui| {
                            for (label, q) in [
                                ("Rust 编程", "Rust 编程"),
                                ("原神", "原神"),
                                ("美食探店", "美食探店"),
                                ("科幻短片", "科幻短片"),
                            ] {
                                if ui.button(label).small().outline().clicked() {
                                    quick = Some(q);
                                }
                            }
                        });
                    });
                return;
            }

            let (title, subtitle) = self.page_meta();
            let resp = self.search_resp.clone();
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                ui.column().gap(2).children(|ui| {
                    ui.text(format!("“{}” 的搜索结果", ellipsis(&keyword, 30)))
                        .text_size(22.0)
                        .font_bold();
                    if let Some(r) = &resp {
                        ui.text(format!(
                            "共约 {} 个结果 · 第 {} / {} 页 · 来自 B 站 WBI 搜索",
                            format_count(r.total),
                            r.page.max(1),
                            r.pages.max(1)
                        ))
                        .text_size(12.0)
                        .muted();
                    } else {
                        ui.text("通过 WBI 签名接口实时检索 B 站视频").text_size(12.0).muted();
                    }
                });
                ui.spacer();
                if let Some(r) = &resp {
                    let pages = r.pages.max(1);
                    let cur = self.search_page;
                    if ui.button("上一页").small().outline().disabled(cur <= 1).clicked() {
                        goto_page = Some(cur - 1);
                    }
                    ui.text(format!("{cur} / {pages}")).text_size(12.5).muted();
                    if ui.button("下一页").small().outline().disabled(cur >= pages).clicked() {
                        goto_page = Some(cur + 1);
                    }
                }
            });

            if self.search_loading {
                ui.column()
                    .w_fill()
                    .h_fill()
                    .justify_center()
                    .items_center()
                    .gap(10)
                    .children(|ui| {
                        ui.text("正在搜索 B 站…").text_size(16.0).font_semibold();
                        ui.text("首次搜索会先获取匿名指纹与 WBI 密钥，随后秒级返回。")
                            .text_size(12.0)
                            .muted();
                    });
                return;
            }
            if let Some(err) = &self.search_error {
                ui.column()
                    .w_fill()
                    .p(20)
                    .gap(10)
                    .rounded(14)
                    .bg(c(SURFACE))
                    .children(|ui| {
                        ui.text("搜索失败").text_size(16.0).font_semibold().text_color(c(RED));
                        ui.text(err.clone()).text_size(12.5).muted();
                        if ui.button("重试").primary().small().icon(IconName::Refresh).clicked() {
                            retry = true;
                        }
                    });
                return;
            }
            let Some(resp) = self.search_resp.clone() else {
                ui.text("输入关键词后按回车开始搜索").muted();
                return;
            };
            if resp.items.is_empty() {
                ui.column()
                    .w_fill()
                    .h_fill()
                    .justify_center()
                    .items_center()
                    .gap(8)
                    .children(|ui| {
                        ui.text("没有找到相关视频").text_size(18.0).font_semibold();
                        ui.text("换一个更短或更常见的关键词试试").muted();
                    });
                return;
            }

            let items = resp.items.clone();
            let mut open_idx: Option<usize> = None;
            ui.scroll()
                .w_fill()
                .h_fill()
                .scrollbar(Scrollbar::Auto)
                .children(|ui| {
                    ui.column().w_fill().gap(8).pr(8).children(|ui| {
                        for (i, card) in items.iter().enumerate() {
                            let r = self.video_row(ui, card, i, RowMode::Search);
                            if r.play {
                                open_idx = Some(i);
                            }
                        }
                    });
                });
            if let Some(i) = open_idx {
                self.open_from_list(items, i, "search", None);
            }
            let _ = (title, subtitle);
        });

        if let Some(q) = quick {
            self.search_input = q.to_string();
            self.submit_search();
        }
        if retry {
            self.retry_search();
        }
        if let Some(p) = goto_page {
            self.search_page(p);
        }
    }

    fn render_favorites_page(&mut self, ui: &mut Ui<'_>) {
        let mut play_idx: Option<usize> = None;
        let mut remove_bvid: Option<String> = None;
        let mut clear_all = false;
        let mut go_explore = false;
        let favorites = self.favorites.clone();
        let confirm = self.confirm_clear_favorites;

        ui.column().w_fill().h_fill().p(24).gap(14).children(|ui| {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                ui.column().gap(2).children(|ui| {
                    ui.text("我的收藏").text_size(22.0).font_bold();
                    ui.text(format!(
                        "{} 个视频 · 保存在本机，应用重启后仍在；点「3D 播放」直接进入曲面巨幕",
                        favorites.len()
                    ))
                    .text_size(12.0)
                    .muted();
                });
                ui.spacer();
                if !favorites.is_empty() {
                    let label = if confirm { "再次点击确认清空" } else { "清空收藏" };
                    if ui.button(label).small().outline().icon(IconName::Trash).clicked() {
                        clear_all = true;
                    }
                }
            });

            if favorites.is_empty() {
                ui.column()
                    .w_fill()
                    .h_fill()
                    .justify_center()
                    .items_center()
                    .gap(12)
                    .children(|ui| {
                        ui.canvas(190.0, 120.0).paint(|p| paint_empty_art(p, 0));
                        ui.text("收藏夹还是空的").text_size(20.0).font_bold();
                        ui.text("在 3D 放映厅点击 ♥，或在搜索 / 历史页收藏喜欢的视频，下次直接从这里开播。")
                            .text_size(13.0)
                            .muted();
                        if ui.button("去 3D 星轨画廊看看").primary().icon(IconName::Compass).clicked() {
                            go_explore = true;
                        }
                    });
                return;
            }

            ui.scroll()
                .w_fill()
                .h_fill()
                .scrollbar(Scrollbar::Auto)
                .children(|ui| {
                    ui.column().w_fill().gap(8).pr(8).children(|ui| {
                        for (i, card) in favorites.iter().enumerate() {
                            let r = self.video_row(ui, card, i, RowMode::Favorite);
                            if r.play {
                                play_idx = Some(i);
                            }
                            if r.secondary {
                                remove_bvid = Some(card.bvid.clone());
                            }
                        }
                    });
                });
        });

        if clear_all {
            if self.confirm_clear_favorites {
                self.confirm_clear_favorites = false;
                self.clear_favorites();
            } else {
                self.confirm_clear_favorites = true;
                self.push_toast("再次点击「清空收藏」以确认清空全部收藏", ToastTone::Info);
            }
        } else if self.confirm_clear_favorites {
            // 只会在用户执行其他操作时重置，这里不强制重置以免按钮点击当帧被吞
        }
        if let Some(bvid) = remove_bvid {
            if let Some(card) = favorites.iter().find(|v| v.bvid == bvid).cloned() {
                self.set_favorite_card(card, false);
            }
        }
        if let Some(i) = play_idx {
            self.open_from_list(favorites, i, "favorites", None);
        }
        if go_explore {
            self.go_explore();
        }
    }

    fn render_history_page(&mut self, ui: &mut Ui<'_>) {
        let mut play_idx: Option<(usize, Option<f64>)> = None;
        let mut remove_bvid: Option<String> = None;
        let mut clear_all = false;
        let mut go_explore = false;
        let history = self.history.clone();
        let confirm = self.confirm_clear_history;

        ui.column().w_fill().h_fill().p(24).gap(14).children(|ui| {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                ui.column().gap(2).children(|ui| {
                    ui.text("观看历史").text_size(22.0).font_bold();
                    ui.text(format!(
                        "{} 条记录 · 最多保留 60 条；进度由 3D 放映厅回传，「继续播放」会从上次位置接着看",
                        history.len()
                    ))
                    .text_size(12.0)
                    .muted();
                });
                ui.spacer();
                if !history.is_empty() {
                    let label = if confirm { "再次点击确认清空" } else { "清空历史" };
                    if ui.button(label).small().outline().icon(IconName::Trash).clicked() {
                        clear_all = true;
                    }
                }
            });

            if history.is_empty() {
                ui.column()
                    .w_fill()
                    .h_fill()
                    .justify_center()
                    .items_center()
                    .gap(12)
                    .children(|ui| {
                        ui.canvas(190.0, 120.0).paint(|p| paint_empty_art(p, 1));
                        ui.text("还没有观看记录").text_size(20.0).font_bold();
                        ui.text("去 3D 星轨画廊挑一个视频，看过的内容与进度会自动出现在这里。")
                            .text_size(13.0)
                            .muted();
                        if ui.button("去 3D 星轨画廊看看").primary().icon(IconName::Compass).clicked() {
                            go_explore = true;
                        }
                    });
                return;
            }

            ui.scroll()
                .w_fill()
                .h_fill()
                .scrollbar(Scrollbar::Auto)
                .children(|ui| {
                    ui.column().w_fill().gap(8).pr(8).children(|ui| {
                        for (i, item) in history.iter().enumerate() {
                            let r = self.video_row(
                                ui,
                                &item.video,
                                i,
                                RowMode::History {
                                    progress: item.progress,
                                    duration: item.duration,
                                    watched_at: item.watched_at,
                                },
                            );
                            if r.play {
                                let near_end = item.duration > 0.0
                                    && item.progress >= item.duration - 5.0
                                    && item.progress > 0.0;
                                let resume = if near_end { None } else { Some(item.progress) };
                                play_idx = Some((i, resume));
                            }
                            if r.secondary {
                                remove_bvid = Some(item.video.bvid.clone());
                            }
                        }
                    });
                });
        });

        if clear_all {
            if self.confirm_clear_history {
                self.clear_history();
            } else {
                self.confirm_clear_history = true;
                self.push_toast("再次点击「清空历史」以确认清空全部记录", ToastTone::Info);
            }
        }
        if let Some(bvid) = remove_bvid {
            self.remove_history_item(&bvid);
        }
        if let Some((i, resume)) = play_idx {
            let list: Vec<VideoCard> = history.into_iter().map(|h| h.video).collect();
            self.open_from_list(list, i, "history", resume);
        }
        if go_explore {
            self.go_explore();
        }
    }

    fn video_row(&mut self, ui: &mut Ui<'_>, card: &VideoCard, index: usize, mode: RowMode) -> RowResult {
        let cover = self.ensure_cover(&card.pic, 320, 180);
        let mut result = RowResult {
            play: false,
            secondary: false,
        };
        let number = format!("{:02}", index + 1);
        ui.row()
            .w_fill()
            .p(10)
            .gap(12)
            .items_center()
            .rounded(14)
            .bg(c(SURFACE))
            .hover(|s| s.bg(c(SURFACE_2)))
            .children(|ui| {
                ui.column().w(28).items_center().children(|ui| {
                    ui.text(number)
                        .text_size(13.0)
                        .font_bold()
                        .text_color(if index < 3 { c(PINK) } else { c(MUTED) });
                });
                render_cover(ui, cover.clone(), 124.0, 70.0);
                ui.column().w_fill().gap(5).children(|ui| {
                    ui.text(ellipsis(&card.title, 52))
                        .w_fill()
                        .text_size(15.0)
                        .font_semibold()
                        .truncate();
                    ui.row().gap(8).items_center().children(|ui| {
                        ui.text(format!("UP · {}", ellipsis(&card.author, 18)))
                            .text_size(12.0)
                            .text_color(c(TEXT_SOFT));
                        ui.text(format!("{} 播放", format_count(card.view)))
                            .text_size(12.0)
                            .muted();
                        if card.danmaku > 0 {
                            ui.text(format!("{} 弹幕", format_count(card.danmaku)))
                                .text_size(12.0)
                                .muted();
                        }
                        if card.duration > 0 {
                            ui.text(format_duration(card.duration)).text_size(12.0).muted();
                        }
                        if !card.tname.is_empty() {
                            pill(ui, &card.tname, c(CYAN));
                        }
                    });
                    match mode {
                        RowMode::Search => {
                            let line = if card.desc.is_empty() {
                                if card.rcmd_reason.is_empty() {
                                    "B 站视频 · 点击右侧按钮进入 3D 放映厅".to_string()
                                } else {
                                    format!("标签：{}", card.rcmd_reason)
                                }
                            } else {
                                card.desc.replace('\n', " ")
                            };
                            ui.text(ellipsis(&line, 80)).text_size(11.5).muted().w_fill().truncate();
                        }
                        RowMode::Favorite => {
                            let mut line = format!("BVID {} · 收藏于本地", card.bvid);
                            if !card.rcmd_reason.is_empty() {
                                line = format!("{} · {}", ellipsis(&card.rcmd_reason, 28), line);
                            }
                            ui.text(line).text_size(11.5).muted().w_fill().truncate();
                        }
                        RowMode::History {
                            progress,
                            duration,
                            watched_at,
                        } => {
                            let frac = if duration > 0.0 {
                                (progress / duration).clamp(0.0, 1.0) as f32
                            } else {
                                0.0
                            };
                            let mut meta = format!("已观看 {:.0}%", frac * 100.0);
                            if duration > 0.0 {
                                meta.push_str(&format!(
                                    " · {} / {}",
                                    format_time_f64(progress),
                                    format_time_f64(duration)
                                ));
                            }
                            meta.push_str(&format!(
                                " · {} 观看 · {} · {}",
                                format_relative(watched_at),
                                card.bvid,
                                card.author
                            ));
                            ui.canvas(Sizing::FILL, 4.0).paint(|p| {
                                let (w, h) = p.size();
                                p.rounded(Rect::new(0.0, 0.0, w, h), h * 0.5, c(0x262B49));
                                if frac > 0.0 {
                                    let stops = [
                                        ColorStop::new(c(PINK), 0.0),
                                        ColorStop::new(c(CYAN), 1.0),
                                    ];
                                    p.fill_gradient(
                                        Rect::new(0.0, 0.0, w * frac, h),
                                        h * 0.5,
                                        GradientShape::Linear(0.0),
                                        &stops,
                                    );
                                }
                            });
                            ui.text(ellipsis(&meta, 72)).text_size(11.5).muted().w_fill().truncate();
                        }
                    }
                });
                match mode {
                    RowMode::Search => {
                        if ui
                            .button("3D 播放")
                            .small()
                            .primary()
                            .icon(IconName::Play)
                            .clicked()
                        {
                            result.play = true;
                        }
                    }
                    RowMode::Favorite => {
                        if ui
                            .button("3D 播放")
                            .small()
                            .primary()
                            .icon(IconName::Play)
                            .clicked()
                        {
                            result.play = true;
                        }
                        if ui
                            .button("")
                            .small()
                            .ghost()
                            .icon_only()
                            .icon(IconName::Trash)
                            .tooltip("取消收藏")
                            .clicked()
                        {
                            result.secondary = true;
                        }
                    }
                    RowMode::History { .. } => {
                        if ui
                            .button("继续播放")
                            .small()
                            .primary()
                            .icon(IconName::Play)
                            .clicked()
                        {
                            result.play = true;
                        }
                        if ui
                            .button("")
                            .small()
                            .ghost()
                            .icon_only()
                            .icon(IconName::Close)
                            .tooltip("删除这条记录")
                            .clicked()
                        {
                            result.secondary = true;
                        }
                    }
                }
            });
        result
    }

    // ------------------------------------------------------------------
    // 设置页
    // ------------------------------------------------------------------

    fn render_settings_page(&mut self, ui: &mut Ui<'_>) {
        let mut patch: SettingsPatch = SettingsPatch::default();
        let mut save_login = false;
        let mut clear_login = false;
        let mut relaunch = false;
        let mut browser = false;
        let mut save_dl_dir = false;
        let mut reset_dl_dir = false;
        let mut open_dl_dir = false;

        let account = self.account.clone();
        let mut quality = self.pref_quality.clone();
        let mut stage_glow = self.pref_stage_glow;
        let mut auto_rotate = self.pref_auto_rotate;
        let mut danmaku = self.pref_danmaku;
        let mut video_quality = self.pref_video_quality.clone();
        let mut dm_opacity = self.pref_danmaku_opacity;
        let mut dm_scale = self.pref_danmaku_scale;
        let mut dm_speed = self.pref_danmaku_speed;
        let mut dm_density = self.pref_danmaku_density.clone();
        let mut dm_area = self.pref_danmaku_area.clone();
        let sess_set = self.sessdata_set;
        let sess_tail = self.sessdata_tail.clone();
        let stage_ready = self.stage_ready;
        let (stage_label, stage_dot) = self.stage_status();
        let stage_error = self.stage.last_error.clone();
        let data_dir = self.data_dir.clone();

        ui.column().w_fill().h_fill().p(24).gap(14).children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                ui.column().gap(2).children(|ui| {
                    ui.text("设置").text_size(22.0).font_bold();
                    ui.text("账号登录态、3D 舞台渲染、视频清晰度与弹幕偏好、本地下载目录")
                        .text_size(12.0)
                        .muted();
                });
            });

            ui.scroll()
                .w_fill()
                .h_fill()
                .scrollbar(Scrollbar::Auto)
                .children(|ui| {
                    ui.column().w_fill().max_w(900).gap(14).pr(8).children(|ui| {
                        // 账号
                        ui.column().w_fill().gap(11).p(18).rounded(16).bg(c(SURFACE)).children(|ui| {
                            ui.row().items_center().gap(8).children(|ui| {
                                ui.text("账号与登录态").text_size(16.5).font_bold();
                                if account.logged_in {
                                    pill(ui, &format!("已登录 · Lv.{}", account.level), c(GREEN));
                                } else {
                                    pill(ui, "匿名访问", c(AMBER));
                                }
                            });
                            if account.logged_in {
                                ui.row().items_center().gap(10).children(|ui| {
                                    ui.canvas(38.0, 38.0).paint(|p| {
                                        let stops = [
                                            ColorStop::new(c(PINK), 0.0),
                                            ColorStop::new(c(VIOLET), 1.0),
                                        ];
                                        p.fill_gradient(
                                            Rect::new(0.0, 0.0, 38.0, 38.0),
                                            19.0,
                                            GradientShape::Linear(45.0),
                                            &stops,
                                        );
                                    });
                                    ui.column().gap(1).children(|ui| {
                                        ui.text(format!("{}  （UID {}）", account.uname, account.mid))
                                            .text_size(14.5)
                                            .font_semibold();
                                        ui.text("SESSDATA 已生效，3D 放映厅会使用你的账号请求视频流。")
                                            .text_size(12.0)
                                            .muted();
                                    });
                                });
                            } else {
                                ui.text("未登录也能浏览热门 / 排行、搜索和 720P 播放；填入 SESSDATA 后可解锁更高画质与账号相关内容。")
                                    .text_size(12.5)
                                    .text_color(c(TEXT_SOFT));
                            }
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text_input(&mut self.sessdata_input)
                                    .password()
                                    .revealable()
                                    .placeholder("粘贴浏览器 Cookie 中的 SESSDATA")
                                    .w(420.0);
                                if ui.button("保存登录态").primary().small().icon(IconName::Check).clicked() {
                                    save_login = true;
                                }
                                if ui.button("清除").outline().small().icon(IconName::Close).clicked() {
                                    clear_login = true;
                                }
                            });
                            let sess_line = if sess_set {
                                format!("当前已保存 SESSDATA（尾号 ••••{sess_tail}），随时可以替换或清除。")
                            } else {
                                "当前未保存 SESSDATA。获取方式：浏览器登录 bilibili.com → 开发者工具 → Application → Cookies → 复制 SESSDATA。".to_string()
                            };
                            ui.text(sess_line).text_size(11.5).muted();
                        });

                        // 3D 舞台偏好
                        ui.column().w_fill().gap(12).p(18).rounded(16).bg(c(SURFACE)).children(|ui| {
                            ui.row().items_center().gap(8).children(|ui| {
                                ui.text("3D 舞台").text_size(16.5).font_bold();
                                ui.row().px(9).h(24).gap(5).items_center().rounded(12).bg(c(SURFACE_2)).children(|ui| {
                                    ui.canvas(7.0, 7.0).paint(|p| {
                                        p.rounded(Rect::new(0.0, 0.0, 7.0, 7.0), 3.5, stage_dot);
                                    });
                                    ui.text(if stage_ready { "在线" } else { stage_label }).text_size(11.0).muted();
                                });
                                if let Some(err) = &stage_error {
                                    ui.text(ellipsis(err, 54)).text_size(11.5).text_color(c(RED));
                                }
                            });

                            ui.row().w_fill().items_center().gap(14).children(|ui| {
                                ui.column().w(250).gap(2).children(|ui| {
                                    ui.text("渲染画质").text_size(14.0).font_semibold();
                                    ui.text("控制 Three.js 像素比、辉光后处理与粒子密度；修改后即时生效并写入 state.json。")
                                        .text_size(11.5)
                                        .muted();
                                });
                                let mut q = quality.clone();
                                let changed = ui.segmented(&mut q).children(|g| {
                                    g.item("high".to_string(), "极致画质");
                                    g.item("balanced".to_string(), "均衡");
                                    g.item("low".to_string(), "省电");
                                });
                                if changed {
                                    quality = q;
                                }
                            });

                            ui.row().w_fill().items_center().gap(14).children(|ui| {
                                ui.column().w(250).gap(2).children(|ui| {
                                    ui.text("舞台炫光").text_size(14.0).font_semibold();
                                    ui.text("关闭后停用 Bloom 辉光后处理与银幕 / 小电视背后的光晕，保留粒子、光束与画质档位；画面更干净、更省 GPU。")
                                        .text_size(11.5)
                                        .muted();
                                });
                                ui.switch(&mut stage_glow, "开启舞台炫光");
                            });

                            ui.row().w_fill().items_center().gap(14).children(|ui| {
                                ui.column().w(250).gap(2).children(|ui| {
                                    ui.text("自动环绕星轨").text_size(14.0).font_semibold();
                                    ui.text("无操作时每 5 秒把下一张卡片转到画廊中央。")
                                        .text_size(11.5)
                                        .muted();
                                });
                                ui.switch(&mut auto_rotate, "开启自动旋转");
                            });

                            ui.row().w_fill().items_center().gap(14).children(|ui| {
                                ui.column().w(250).gap(2).children(|ui| {
                                    ui.text("3D 放映厅弹幕").text_size(14.0).font_semibold();
                                    ui.text("把热门评论做成漂浮在曲面巨幕前的弹幕层。")
                                        .text_size(11.5)
                                        .muted();
                                });
                                ui.switch(&mut danmaku, "开启弹幕层");
                            });

                            ui.row().w_fill().gap(8).children(|ui| {
                                if ui.button("重载 3D 舞台").outline().icon(IconName::RotateCcw).clicked() {
                                    relaunch = true;
                                }
                                if ui
                                    .button("在浏览器打开 3D 网页版")
                                    .primary()
                                    .icon(IconName::ExternalLink)
                                    .clicked()
                                {
                                    browser = true;
                                }
                            });
                        });

                        // 播放与弹幕偏好
                        ui.column().w_fill().gap(12).p(18).rounded(16).bg(c(SURFACE)).children(|ui| {
                            ui.row().items_center().gap(8).children(|ui| {
                                ui.text("播放与弹幕").text_size(16.5).font_bold();
                                pill(ui, "即时生效", c(CYAN));
                            });
                            ui.text("清晰度偏好会同步到 3D 放映厅（顶部标签也可随时切换）；弹幕设置对放映厅弹幕层即时生效并持久化。")
                                .text_size(11.5)
                                .muted();

                            ui.row().w_fill().items_center().gap(14).children(|ui| {
                                ui.column().w(250).gap(2).children(|ui| {
                                    ui.text("视频清晰度").text_size(14.0).font_semibold();
                                    ui.text("自动由 B 站返回当前可得最高档；UGC 稿件 360P/720P 切换真实生效，完整 PGC 剧集匿名通常仅 360P。")
                                        .text_size(11.5)
                                        .muted();
                                });
                                ui.segmented(&mut video_quality).children(|g| {
                                    g.item("auto".to_string(), "自动");
                                    g.item("1080".to_string(), "1080P");
                                    g.item("720".to_string(), "720P");
                                    g.item("480".to_string(), "480P");
                                    g.item("360".to_string(), "360P");
                                });
                            });

                            ui.row().w_fill().items_center().gap(14).children(|ui| {
                                ui.column().w(250).gap(2).children(|ui| {
                                    ui.text("弹幕开关").text_size(14.0).font_semibold();
                                    ui.text("把热门评论做成漂浮在曲面巨幕前的弹幕层。")
                                        .text_size(11.5)
                                        .muted();
                                });
                                ui.switch(&mut danmaku, "开启弹幕层");
                            });

                            ui.row().w_fill().items_center().gap(14).children(|ui| {
                                ui.column().w(250).gap(2).children(|ui| {
                                    ui.text("弹幕不透明度").text_size(14.0).font_semibold();
                                    ui.text("避免弹幕过亮遮挡画面。")
                                        .text_size(11.5)
                                        .muted();
                                });
                                let mut opq = format!("{dm_opacity:.2}");
                                if ui.segmented(&mut opq).children(|g| {
                                    g.item("0.50".to_string(), "50%");
                                    g.item("0.70".to_string(), "70%");
                                    g.item("0.85".to_string(), "85%");
                                    g.item("1.00".to_string(), "100%");
                                }) {
                                    if let Ok(v) = opq.parse::<f64>() {
                                        dm_opacity = v;
                                    }
                                }
                            });

                            ui.row().w_fill().items_center().gap(14).children(|ui| {
                                ui.column().w(250).gap(2).children(|ui| {
                                    ui.text("弹幕字号").text_size(14.0).font_semibold();
                                    ui.text("小 / 中 / 大 / 特大四档。")
                                        .text_size(11.5)
                                        .muted();
                                });
                                let mut sc = format!("{dm_scale:.2}");
                                if ui.segmented(&mut sc).children(|g| {
                                    g.item("0.80".to_string(), "小");
                                    g.item("1.00".to_string(), "中");
                                    g.item("1.25".to_string(), "大");
                                    g.item("1.50".to_string(), "特大");
                                }) {
                                    if let Ok(v) = sc.parse::<f64>() {
                                        dm_scale = v;
                                    }
                                }
                            });

                            ui.row().w_fill().items_center().gap(14).children(|ui| {
                                ui.column().w(250).gap(2).children(|ui| {
                                    ui.text("弹幕速度").text_size(14.0).font_semibold();
                                    ui.text("控制弹幕从右向左滚动的快慢。")
                                        .text_size(11.5)
                                        .muted();
                                });
                                let mut sp = format!("{dm_speed:.2}");
                                if ui.segmented(&mut sp).children(|g| {
                                    g.item("0.70".to_string(), "慢");
                                    g.item("1.00".to_string(), "标准");
                                    g.item("1.40".to_string(), "快");
                                }) {
                                    if let Ok(v) = sp.parse::<f64>() {
                                        dm_speed = v;
                                    }
                                }
                            });

                            ui.row().w_fill().items_center().gap(14).children(|ui| {
                                ui.column().w(250).gap(2).children(|ui| {
                                    ui.text("弹幕密度").text_size(14.0).font_semibold();
                                    ui.text("调整同屏弹幕数量与投放间隔。")
                                        .text_size(11.5)
                                        .muted();
                                });
                                ui.segmented(&mut dm_density).children(|g| {
                                    g.item("sparse".to_string(), "稀疏");
                                    g.item("normal".to_string(), "标准");
                                    g.item("dense".to_string(), "密集");
                                });
                            });

                            ui.row().w_fill().items_center().gap(14).children(|ui| {
                                ui.column().w(250).gap(2).children(|ui| {
                                    ui.text("弹幕显示区域").text_size(14.0).font_semibold();
                                    ui.text("全屏铺满弹幕层，或只显示在上半屏。")
                                        .text_size(11.5)
                                        .muted();
                                });
                                ui.segmented(&mut dm_area).children(|g| {
                                    g.item("full".to_string(), "全屏");
                                    g.item("half".to_string(), "上半屏");
                                });
                            });
                        });

                        // 下载与本地文件
                        ui.column().w_fill().gap(11).p(18).rounded(16).bg(c(SURFACE)).children(|ui| {
                            ui.row().items_center().gap(8).children(|ui| {
                                ui.text("下载与本地文件").text_size(16.5).font_bold();
                                if self.pref_download_dir.trim().is_empty() {
                                    pill(ui, "默认目录 · data/downloads", c(MUTED));
                                } else {
                                    pill(ui, "自定义目录", c(GREEN));
                                }
                                if self.downloads.ffmpeg {
                                    pill(ui, "ffmpeg 已就绪", c(GREEN));
                                } else {
                                    pill(ui, "未检测到 ffmpeg · 仅单文件直下", c(AMBER));
                                }
                            });
                            ui.text("下载的视频统一保存到该目录；留空使用默认目录 data/downloads。DASH 清晰度需要 ffmpeg 合流，未检测到 ffmpeg 时自动改用单文件 MP4 直下。")
                                .text_size(11.5)
                                .muted();
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text_input(&mut self.dl_dir_input)
                                    .placeholder("留空使用默认目录；或填写本机绝对路径，如 D:\\Videos\\BiliStage")
                                    .w(520.0);
                                if ui.button("保存目录").primary().small().icon(IconName::Check).clicked() {
                                    save_dl_dir = true;
                                }
                                if ui.button("恢复默认").outline().small().icon(IconName::RotateCcw).clicked() {
                                    reset_dl_dir = true;
                                }
                                if ui.button("打开当前目录").outline().small().icon(IconName::FolderOpen).clicked() {
                                    open_dl_dir = true;
                                }
                            });
                            ui.text(format!("当前生效目录：{}", self.downloads.dir))
                                .text_size(11.5)
                                .muted()
                                .truncate();
                        });

                        // 关于
                        ui.column().w_fill().gap(8).p(18).rounded(16).bg(c(SURFACE)).children(|ui| {
                            ui.text("关于 BiliStage").text_size(16.5).font_bold();
                            about_row(ui, "版本", "v1.6.0 · BiliStage 哔哩星幕");
                            about_row(
                                ui,
                                "技术栈",
                                "Rust 2024 · CPUI 0.4.3（CPU 原生界面）· Vite 8 · Three.js r188 · WebView2",
                            );
                            about_row(
                                ui,
                                "混合架构",
                                "CPUI 负责侧栏、顶栏、列表、设置与播放条；WebView2 子窗口只承载 Three.js 3D 舞台，按舞台区域实时对齐。",
                            );
                            about_row(
                                ui,
                                "实时混流",
                                "DASH 高清档位由 ffmpeg 边下边混为 fMP4，经 MSE 秒开播放并支持拖动，同时自动缓存 faststart MP4 供再次打开秒开。",
                            );
                            about_row(
                                ui,
                                "舞台炫光",
                                "设置页可关闭 Bloom 辉光后处理与银幕 / 小电视背后光晕；放映厅底部控制条另有「炫光」快捷开关，即时生效并持久化。",
                            );
                            about_row(ui, "数据目录", &data_dir);
                            about_row(
                                ui,
                                "隐私与缓存",
                                "收藏、历史、设置仅保存在本机 state.json；图片/视频经本地 127.0.0.1 代理并带 B 站 Referer，临时文件全部写入项目运行目录。",
                            );
                        });
                    });
                });
        });

        if quality != self.pref_quality {
            patch.stage_quality = Some(quality);
        }
        if stage_glow != self.pref_stage_glow {
            patch.stage_glow = Some(stage_glow);
        }
        if auto_rotate != self.pref_auto_rotate {
            patch.auto_rotate = Some(auto_rotate);
        }
        if danmaku != self.pref_danmaku {
            patch.danmaku = Some(danmaku);
        }
        if video_quality != self.pref_video_quality {
            patch.video_quality = Some(video_quality);
        }
        if (dm_opacity - self.pref_danmaku_opacity).abs() > 1e-6 {
            patch.danmaku_opacity = Some(dm_opacity);
        }
        if (dm_scale - self.pref_danmaku_scale).abs() > 1e-6 {
            patch.danmaku_scale = Some(dm_scale);
        }
        if (dm_speed - self.pref_danmaku_speed).abs() > 1e-6 {
            patch.danmaku_speed = Some(dm_speed);
        }
        if dm_density != self.pref_danmaku_density {
            patch.danmaku_density = Some(dm_density);
        }
        if dm_area != self.pref_danmaku_area {
            patch.danmaku_area = Some(dm_area);
        }
        if save_login {
            self.save_login();
        }
        if save_dl_dir {
            let dir_value = self.dl_dir_input.trim().to_string();
            let mut p = SettingsPatch::default();
            p.download_dir = Some(dir_value);
            self.apply_settings(p);
            self.push_toast("下载目录已保存", ToastTone::Success);
        }
        if reset_dl_dir {
            self.dl_dir_input.clear();
            let mut p = SettingsPatch::default();
            p.download_dir = Some(String::new());
            self.apply_settings(p);
            self.push_toast("下载目录已恢复为默认 data/downloads", ToastTone::Info);
        }
        if open_dl_dir {
            self.reveal_download_id(None);
        }
        if clear_login {
            self.clear_login();
        }
        if relaunch {
            self.relaunch_stage();
        }
        if browser {
            self.open_web_version();
        }
        if patch.sessdata.is_some()
            || patch.stage_quality.is_some()
            || patch.stage_glow.is_some()
            || patch.auto_rotate.is_some()
            || patch.danmaku.is_some()
            || patch.video_quality.is_some()
            || patch.danmaku_opacity.is_some()
            || patch.danmaku_scale.is_some()
            || patch.danmaku_speed.is_some()
            || patch.danmaku_density.is_some()
            || patch.danmaku_area.is_some()
            || patch.download_dir.is_some()
        {
            self.apply_settings(patch);
        }
    }

    // ------------------------------------------------------------------
    // 底部播放控制条
    // ------------------------------------------------------------------

    fn render_playerbar(&mut self, ui: &mut Ui<'_>) {
        let Some(np) = self.now_playing.as_ref().map(|n| {
            (
                n.video.clone(),
                n.playing,
                n.time,
                n.duration,
                n.quality.clone(),
                n.stage_error.clone(),
            )
        }) else {
            ui.row()
                .w_fill()
                .h(PLAYERBAR_H as i32)
                .px(18)
                .gap(12)
                .items_center()
                .bg(c(PLAYERBAR))
                .children(|ui| {
                    ui.canvas(34.0, 34.0).paint(|p| paint_logo(p, 34.0));
                    ui.column().gap(1).children(|ui| {
                        ui.text("3D 放映厅待机中").text_size(13.5).font_semibold();
                        ui.text("在星轨画廊选一张卡片，或在收藏 / 搜索页点播；播放进度会实时回传到 CPUI。")
                            .text_size(11.5)
                            .muted();
                    });
                    ui.spacer();
                    for label in ["CPUI 原生控制台", "WebView2 舞台", "本地代理播放"] {
                        ui.row()
                            .px(10)
                            .h(26)
                            .items_center()
                            .rounded(13)
                            .bg(c(SURFACE))
                            .children(|ui| {
                                ui.text(label).text_size(11.0).muted();
                            });
                    }
                });
            return;
        };

        let (video, playing, time, duration, quality, stage_error) = np;
        let cover = self.ensure_cover(&video.pic, 320, 180);
        let fav = self.is_favorite(&video.bvid);
        let on_stage_page = matches!(self.route, Route::Explore | Route::Watch);
        let quality_text = if stage_error.is_some() { "播放受限".to_string() } else { quality.clone() };
        let quality_color = if stage_error.is_some() { c(RED) } else { c(CYAN) };
        let mut play_clicked = false;
        let mut prev_clicked = false;
        let mut next_clicked = false;
        let mut fav_clicked = false;
        let mut external_clicked = false;
        let mut immersive_clicked = false;
        let mut fullscreen_clicked = false;
        let mut download_clicked = false;
        let frac = if duration > 0.0 {
            (time / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        ui.row()
            .w_fill()
            .h(PLAYERBAR_H as i32)
            .px(18)
            .gap(12)
            .items_center()
            .bg(c(PLAYERBAR))
            .children(|ui| {
                render_cover(ui, cover, 88.0, 50.0);
                ui.column().w(250).gap(2).children(|ui| {
                    ui.text(ellipsis(&video.title, 28))
                        .w_fill()
                        .text_size(13.5)
                        .font_semibold()
                        .truncate();
                    ui.row().gap(6).items_center().children(|ui| {
                        ui.text(format!("UP · {}", ellipsis(&video.author, 14)))
                            .text_size(11.5)
                            .muted();
                        ui.text("·").text_size(11.5).muted();
                        ui.text(quality_text).text_size(11.5).text_color(quality_color);
                    });
                });
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.row()
                        .w_fill()
                        .justify_center()
                        .items_center()
                        .gap(6)
                        .children(|ui| {
                            if ui
                                .button("")
                                .icon(IconName::SkipBack)
                                .icon_only()
                                .ghost()
                                .small()
                                .tooltip("上一首 / 回到开头")
                                .clicked()
                            {
                                prev_clicked = true;
                            }
                            let icon = if playing { IconName::Pause } else { IconName::Play };
                            if ui
                                .button("")
                                .icon(icon)
                                .icon_only()
                                .primary()
                                .tooltip(if playing { "暂停" } else { "播放" })
                                .clicked()
                            {
                                play_clicked = true;
                            }
                            if ui
                                .button("")
                                .icon(IconName::SkipForward)
                                .icon_only()
                                .ghost()
                                .small()
                                .tooltip("队列里的下一个视频")
                                .clicked()
                            {
                                next_clicked = true;
                            }
                        });
                    ui.canvas(Sizing::FILL, 5.0).paint(|p| {
                        let (w, h) = p.size();
                        p.rounded(Rect::new(0.0, 0.0, w, h), h * 0.5, c(0x252A47));
                        if frac > 0.0 {
                            let stops = [
                                ColorStop::new(c(PINK), 0.0),
                                ColorStop::new(c(CYAN), 1.0),
                            ];
                            p.fill_gradient(
                                Rect::new(0.0, 0.0, w * frac, h),
                                h * 0.5,
                                GradientShape::Linear(0.0),
                                &stops,
                            );
                            let kx = (w * frac - 4.0).clamp(0.0, (w - 8.0).max(0.0));
                            p.rounded(Rect::new(kx, 0.0, kx + 8.0, h), h * 0.5, c(WHITE));
                        }
                    });
                    ui.row().w_fill().justify_between().children(|ui| {
                        ui.text(format_time_f64(time)).text_size(10.5).muted();
                        if playing {
                            ui.text("正在 3D 放映厅播放").text_size(10.5).muted();
                        } else if let Some(err) = &stage_error {
                            ui.text(ellipsis(err, 30)).text_size(10.5).text_color(c(RED));
                        } else {
                            ui.text("已暂停").text_size(10.5).muted();
                        }
                        ui.text(format_time_f64(duration)).text_size(10.5).muted();
                    });
                });
                ui.row().gap(2).items_center().children(|ui| {
                    let fav_clicked_now = if fav {
                        ui.button("")
                            .icon(IconName::Heart)
                            .icon_only()
                            .primary()
                            .tooltip("取消收藏")
                            .clicked()
                    } else {
                        ui.button("")
                            .icon(IconName::Heart)
                            .icon_only()
                            .ghost()
                            .tooltip("收藏到本地")
                            .clicked()
                    };
                    if fav_clicked_now {
                        fav_clicked = true;
                    }
                    if ui
                        .button("")
                        .icon(IconName::DownloadLine)
                        .icon_only()
                        .ghost()
                        .tooltip("下载当前视频（按设置中的清晰度偏好）")
                        .clicked()
                    {
                        download_clicked = true;
                    }
                    if ui
                        .button("")
                        .icon(IconName::ExternalLink)
                        .icon_only()
                        .ghost()
                        .tooltip("在 B 站网页打开此视频")
                        .clicked()
                    {
                        external_clicked = true;
                    }
                    if on_stage_page {
                        if ui
                            .button("")
                            .icon(IconName::Expand)
                            .icon_only()
                            .ghost()
                            .tooltip("真全屏（F11）")
                            .clicked()
                        {
                            fullscreen_clicked = true;
                        }
                        if ui
                            .button("")
                            .icon(IconName::Shrink)
                            .icon_only()
                            .ghost()
                            .tooltip("沉浸 3D")
                            .clicked()
                        {
                            immersive_clicked = true;
                        }
                    }
                });
            });

        if play_clicked {
            self.toggle_play();
        }
        if prev_clicked {
            self.prev_video();
        }
        if next_clicked {
            self.next_video();
        }
        if fav_clicked {
            self.toggle_favorite_current();
        }
        if external_clicked {
            self.open_video_in_bilibili();
        }
        if immersive_clicked {
            let target = !self.immersive;
            self.set_immersive(target);
        }
        if fullscreen_clicked {
            self.set_fullscreen(true);
        }
        if download_clicked {
            self.start_download_current();
        }
    }
}

// ---------------------------------------------------------------------------
// 通用小部件与 Canvas 绘制
// ---------------------------------------------------------------------------

fn category_icon(icon: &str) -> IconName {
    match icon {
        "flame" => IconName::Flame,
        "star" => IconName::Star,
        "film" => IconName::Film,
        "playSquare" => IconName::PlaySquare,
        "sparkle" => IconName::Sparkle,
        "music" => IconName::Music,
        "musicNote" => IconName::MusicNote,
        "rocket" => IconName::Rocket,
        "lightbulb" => IconName::Lightbulb,
        "cpu" => IconName::Cpu,
        "award" => IconName::Award,
        "truck" => IconName::Truck,
        "sun" => IconName::Sun,
        "coffee" => IconName::Coffee,
        "heart" => IconName::Heart,
        "zap" => IconName::Zap,
        "palette" => IconName::Palette,
        "globe" => IconName::Globe,
        "smile" => IconName::Smile,
        "video" => IconName::Video,
        "book" => IconName::Bookmark,
        "monitor" => IconName::Monitor,
        _ => IconName::Compass,
    }
}

fn pill(ui: &mut Ui<'_>, text: &str, color: Color) {
    ui.row()
        .px(8)
        .h(21)
        .items_center()
        .rounded(10)
        .bg(color.alpha(0.16))
        .children(|ui| {
            ui.text(text).text_size(10.5).font_medium().text_color(color);
        });
}

fn format_bytes(n: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let v = n as f64;
    if v >= GB {
        format!("{:.2} GB", v / GB)
    } else if v >= MB {
        format!("{:.1} MB", v / MB)
    } else if v >= KB {
        format!("{:.0} KB", v / KB)
    } else {
        format!("{n} B")
    }
}

fn format_speed(bytes_per_sec: u64) -> String {
    if bytes_per_sec == 0 {
        return String::new();
    }
    format!("{}/s", format_bytes(bytes_per_sec))
}

fn about_row(ui: &mut Ui<'_>, label: &str, value: &str) {
    ui.row().w_fill().gap(12).children(|ui| {
        ui.column().w(88).children(|ui| {
            ui.text(label).text_size(12.5).muted();
        });
        ui.column().w_fill().children(|ui| {
            ui.text(value).text_size(12.5).text_color(c(TEXT_SOFT));
        });
    });
}

fn render_cover(ui: &mut Ui<'_>, cover: Option<Arc<Bitmap>>, w: f32, h: f32) {
    if let Some(bm) = cover {
        ui.image(bm.as_ref()).w(w).h(h);
    } else {
        ui.canvas(w, h).paint(|p| {
            let stops = [
                ColorStop::new(Color::hex(0x1B2140), 0.0),
                ColorStop::new(Color::hex(0x2B1B3D), 0.55),
                ColorStop::new(Color::hex(0x14344A), 1.0),
            ];
            p.fill_gradient(
                Rect::new(0.0, 0.0, w, h),
                8.0,
                GradientShape::Linear(35.0),
                &stops,
            );
            // 玻璃高光与播放三角
            let cx = w * 0.5;
            let cy = h * 0.5;
            let r = (h * 0.20).max(6.0);
            p.line((cx - r * 0.45, cy - r), (cx + r * 0.9, cy), 2.5, c(WHITE).alpha(0.9));
            p.line((cx + r * 0.9, cy), (cx - r * 0.45, cy + r), 2.5, c(WHITE).alpha(0.9));
            p.line((cx - r * 0.45, cy + r), (cx - r * 0.45, cy - r), 2.5, c(WHITE).alpha(0.9));
        });
    }
}

fn paint_logo(p: &mut cpui::Painter<'_>, s: f32) {
    let stops = [
        ColorStop::new(c(PINK), 0.0),
        ColorStop::new(c(VIOLET), 0.52),
        ColorStop::new(c(CYAN), 1.0),
    ];
    p.fill_gradient(
        Rect::new(0.0, 0.0, s, s),
        s * 0.29,
        GradientShape::Linear(45.0),
        &stops,
    );
    // 小电视：两根天线 + 机身 + 屏幕 + 眼睛
    let body = Rect::new(s * 0.22, s * 0.34, s * 0.78, s * 0.80);
    p.rounded(body, s * 0.11, c(WHITE).alpha(0.96));
    let screen = Rect::new(s * 0.28, s * 0.41, s * 0.72, s * 0.74);
    p.rounded(screen, s * 0.08, Color::hex(0x171126));
    p.line((s * 0.41, s * 0.35), (s * 0.31, s * 0.22), s * 0.055, c(WHITE).alpha(0.95));
    p.line((s * 0.59, s * 0.35), (s * 0.70, s * 0.23), s * 0.055, c(WHITE).alpha(0.95));
    p.rounded(Rect::new(s * 0.37, s * 0.50, s * 0.44, s * 0.64), s * 0.035, c(WHITE));
    p.rounded(Rect::new(s * 0.56, s * 0.50, s * 0.63, s * 0.64), s * 0.035, c(WHITE));
}

fn paint_stage_hero(p: &mut cpui::Painter<'_>) {
    let (w, h) = p.size();
    let stops = [
        ColorStop::new(Color::hex(0x0B0F24), 0.0),
        ColorStop::new(Color::hex(0x201231), 0.55),
        ColorStop::new(Color::hex(0x0B1830), 1.0),
    ];
    p.fill_gradient(
        Rect::new(0.0, 0.0, w, h),
        20.0,
        GradientShape::Linear(120.0),
        &stops,
    );
    // 透视网格地面
    for i in 0..12 {
        let t = i as f32 / 11.0;
        let y = h * 0.62 + t * h * 0.38;
        p.line((0.0, y), (w, y), 1.0, c(CYAN).alpha(0.06 + 0.07 * t));
    }
    for i in 0..17 {
        let t = i as f32 / 16.0;
        let x_top = w * 0.5 + (t - 0.5) * w * 0.42;
        let x_bot = w * 0.5 + (t - 0.5) * w * 1.2;
        p.line((x_top, h * 0.62), (x_bot, h), 1.0, c(CYAN).alpha(0.07));
    }
    let cx = w * 0.5;
    let cy = h * 0.50;
    // 轨道环
    p.circle((cx, cy), 70.0, 1.5, c(PINK).alpha(0.55));
    p.circle((cx, cy), 96.0, 1.2, c(CYAN).alpha(0.28));
    p.circle((cx, cy), 122.0, 1.0, c(VIOLET).alpha(0.22));
    // 两侧悬浮卡片
    for (x, col_hex, sgn) in [(cx - 186.0, PINK, -1.0_f32), (cx + 128.0, CYAN, 1.0_f32)] {
        let y = cy - 36.0 + sgn * 12.0;
        p.rounded(Rect::new(x, y, x + 58.0, y + 34.0), 7.0, c(0x141A33));
        let card_stops = [
            ColorStop::new(c(col_hex).alpha(0.55), 0.0),
            ColorStop::new(c(VIOLET).alpha(0.25), 1.0),
        ];
        p.fill_gradient(
            Rect::new(x + 3.0, y + 3.0, x + 55.0, y + 31.0),
            5.0,
            GradientShape::Linear(45.0),
            &card_stops,
        );
        p.line((x + 25.0, y + 11.0), (x + 37.0, y + 17.0), 2.0, c(WHITE).alpha(0.85));
        p.line((x + 37.0, y + 17.0), (x + 25.0, y + 23.0), 2.0, c(WHITE).alpha(0.85));
        p.line((x + 25.0, y + 23.0), (x + 25.0, y + 11.0), 2.0, c(WHITE).alpha(0.85));
    }
    // 中心小电视
    let bx0 = cx - 56.0;
    let by0 = cy - 46.0;
    p.line((cx - 22.0, by0 + 2.0), (cx - 46.0, by0 - 34.0), 4.0, c(WHITE).alpha(0.95));
    p.line((cx + 22.0, by0 + 2.0), (cx + 46.0, by0 - 30.0), 4.0, c(WHITE).alpha(0.95));
    p.rounded(Rect::new(cx - 50.0, by0 - 40.0, cx - 34.0, by0 - 24.0), 8.0, c(CYAN));
    p.rounded(Rect::new(cx + 38.0, by0 - 36.0, cx + 54.0, by0 - 20.0), 8.0, c(PINK));
    p.rounded(Rect::new(bx0, by0, bx0 + 112.0, by0 + 86.0), 18.0, c(PINK));
    p.rounded(Rect::new(bx0 + 4.0, by0 + 4.0, bx0 + 108.0, by0 + 82.0), 15.0, c(0x0D1024));
    let scr_stops = [
        ColorStop::new(c(PINK), 0.0),
        ColorStop::new(c(VIOLET), 0.55),
        ColorStop::new(c(CYAN), 1.0),
    ];
    p.fill_gradient(
        Rect::new(bx0 + 12.0, by0 + 12.0, bx0 + 100.0, by0 + 74.0),
        11.0,
        GradientShape::Linear(55.0),
        &scr_stops,
    );
    // 屏幕高光
    p.rounded(
        Rect::new(bx0 + 18.0, by0 + 17.0, bx0 + 94.0, by0 + 40.0),
        8.0,
        c(WHITE).alpha(0.16),
    );
    // 眼睛
    p.rounded(Rect::new(cx - 26.0, cy - 16.0, cx - 13.0, cy + 14.0), 6.0, c(WHITE).alpha(0.96));
    p.rounded(Rect::new(cx + 13.0, cy - 16.0, cx + 26.0, cy + 14.0), 6.0, c(WHITE).alpha(0.96));
    // 星点
    for (x, y, r, cc) in [
        (cx - 160.0, cy - 70.0, 2.0, WHITE),
        (cx + 150.0, cy - 64.0, 2.4, CYAN),
        (cx + 196.0, cy + 38.0, 1.8, PINK),
        (cx - 110.0, cy - 92.0, 1.6, WHITE),
        (cx + 76.0, cy - 94.0, 1.8, PINK),
    ] {
        p.rounded(Rect::new(x - r, y - r, x + r, y + r), r, c(cc).alpha(0.85));
    }
}

fn paint_search_art(p: &mut cpui::Painter<'_>) {
    let (w, h) = p.size();
    let stops = [
        ColorStop::new(Color::hex(0x111730), 0.0),
        ColorStop::new(Color::hex(0x241431), 1.0),
    ];
    p.fill_gradient(Rect::new(0.0, 0.0, w, h), 18.0, GradientShape::Linear(110.0), &stops);
    p.circle((w * 0.48, h * 0.47), 30.0, 5.0, c(PINK));
    p.line((w * 0.55 + 8.0, h * 0.55 + 8.0), (w * 0.68, h * 0.76), 7.0, c(CYAN));
    p.circle((w * 0.20, h * 0.28), 2.0, 2.0, c(CYAN).alpha(0.8));
    p.circle((w * 0.82, h * 0.26), 1.6, 1.6, c(PINK).alpha(0.8));
    p.circle((w * 0.80, h * 0.70), 1.4, 1.4, c(WHITE).alpha(0.6));
}

fn paint_empty_art(p: &mut cpui::Painter<'_>, kind: u8) {
    let (w, h) = p.size();
    let (c1, c2) = if kind == 0 { (PINK, VIOLET) } else { (CYAN, VIOLET) };
    let stops = [
        ColorStop::new(c(c1).alpha(0.32), 0.0),
        ColorStop::new(c(c2).alpha(0.20), 1.0),
    ];
    p.fill_gradient(Rect::new(0.0, 0.0, w, h), 22.0, GradientShape::Linear(130.0), &stops);
    let cx = w * 0.5;
    let cy = h * 0.5;
    p.circle((cx, cy), 34.0, 2.0, c(c1).alpha(0.75));
    p.circle((cx, cy), 22.0, 2.0, c(c2).alpha(0.6));
    if kind == 0 {
        // 心形线
        p.line((cx, cy + 12.0), (cx - 17.0, cy - 5.0), 3.0, c(PINK));
        p.line((cx - 17.0, cy - 5.0), (cx - 8.0, cy - 16.0), 3.0, c(PINK));
        p.line((cx - 8.0, cy - 16.0), (cx, cy - 8.0), 3.0, c(PINK));
        p.line((cx, cy - 8.0), (cx + 8.0, cy - 16.0), 3.0, c(PINK));
        p.line((cx + 8.0, cy - 16.0), (cx + 17.0, cy - 5.0), 3.0, c(PINK));
        p.line((cx + 17.0, cy - 5.0), (cx, cy + 12.0), 3.0, c(PINK));
    } else {
        p.line((cx, cy - 20.0), (cx, cy + 10.0), 3.0, c(CYAN));
        p.line((cx, cy + 10.0), (cx - 14.0, cy + 20.0), 3.0, c(CYAN));
        p.line((cx, cy + 10.0), (cx + 14.0, cy + 20.0), 3.0, c(CYAN));
    }
}