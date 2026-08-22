//! GPUI desktop UI (gpui-component).
//!
//! Single window with three pages, driven from a left sidebar:
//! - Device — printer connection/status
//! - Print — label content + live preview + print parameters
//! - Server — HTTP API management
//!
//! Layout responds to the window width: the sidebar collapses to an
//! icon-only rail below a threshold, and the print page stacks its
//! preview column below the form when there is no room for two columns.
//!
//! The UI never waits on the printer directly: actions are dispatched onto
//! the app's tokio runtime and state is polled from shared snapshots.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AppContext, Context, Div, ElementId, Entity, FontWeight, Hsla, Image, ImageFormat, ImageSource,
    InteractiveElement as _, IntoElement, ParentElement, Render, StatefulInteractiveElement as _,
    Styled, Window, div, img, prelude::FluentBuilder as _, px,
};

use gpui_component::{
    ActiveTheme, Disableable as _, Icon, IconName, PixelsExt as _, Selectable, Sizable as _, Theme,
    ThemeMode, TitleBar, WindowExt,
    button::Button as Btn,
    button::ButtonVariants,
    description_list::DescriptionList,
    divider::Divider,
    group_box::{GroupBox, GroupBoxVariant, GroupBoxVariants as _},
    h_flex,
    input::Input,
    input::InputState,
    label::Label,
    slider::Slider,
    slider::SliderState,
    switch::Switch,
    tab::{Tab as TabC, TabBar},
    v_flex,
};

use niimblue_core::error::Result;
use niimblue_core::image::{
    BarcodeContent, BarcodeKind, Content, LabelSpec, QrContent, TextContent, preview_png,
};
use niimblue_core::jobs::PrintRequest;
use niimblue_core::model::{
    ConnectionState, DEFAULT_PAPER_SIZES, JobStatus, PostProcess, PrintDirection, PrintParams,
};
use niimblue_core::printer::transport::TransportKind;
use niimblue_core::state::AppState;
use niimblue_server::HttpServer;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Device,
    Print,
    Server,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ContentType {
    Text,
    Qr,
    Barcode,
}

const POST_PROCESS_LABELS: &[(&str, PostProcess)] = &[
    ("阈值", PostProcess::Threshold),
    ("抖动", PostProcess::Dither),
    ("Bayer 2", PostProcess::Bayer2),
    ("Bayer 4", PostProcess::Bayer4),
    ("Bayer 8", PostProcess::Bayer8),
    ("Floyd·S", PostProcess::FloydSteinberg),
    ("JJN", PostProcess::Jjn),
    ("Stucki", PostProcess::Stucki),
];

const BARCODE_KINDS: &[(&str, BarcodeKind)] = &[
    ("Code 128", BarcodeKind::Code128),
    ("Code 39", BarcodeKind::Code39),
    ("EAN-13", BarcodeKind::Ean13),
];

/// Cached label preview: keyed by every input that changes the pixels, so the
/// rasterization only re-runs (per keystroke) when it actually matters.
struct Preview {
    key: String,
    png: Option<Vec<u8>>,
    error: Option<String>,
}

pub struct Home {
    state: Arc<AppState>,
    server: HttpServer,
    config_path: PathBuf,
    theme_mode: ThemeMode,
    tab: Tab,
    // Device page
    transport: TransportKind,
    // Print page
    paper_idx: usize,
    direction: PrintDirection,
    content_type: ContentType,
    text_input: Entity<InputState>,
    font_mm: Entity<SliderState>,
    qr_input: Entity<InputState>,
    barcode_kind: usize,
    barcode_input: Entity<InputState>,
    density: Entity<SliderState>,
    speed: Entity<SliderState>,
    quantity: Entity<SliderState>,
    post_idx: usize,
    preview: Option<Preview>,
    // Server page
    host_input: Entity<InputState>,
    port_input: Entity<InputState>,
    // Last known jobs (refreshed by the ticker)
    jobs: Vec<niimblue_core::model::Job>,
}

impl Home {
    /// Create the home view. Receives the shared pieces individually instead
    /// of the whole `App` so the UI crate stays independent of the
    /// (bin-level) lifecycle glue.
    pub fn new(
        state: Arc<AppState>,
        server: HttpServer,
        config_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let cfg = state.config.read().clone();
        let printer_cfg = cfg.printer.clone();
        let theme_mode = cx.theme().mode;

        let hs = Self {
            theme_mode,
            text_input: cx.new(|cx| InputState::new(window, cx).placeholder("标签文本…")),
            font_mm: cx.new(|_cx| {
                SliderState::new()
                    .min(2.0)
                    .max(12.0)
                    .step(0.5)
                    .default_value(4.0)
            }),
            qr_input: cx.new(|cx| InputState::new(window, cx).placeholder("二维码内容…")),
            barcode_kind: 0,
            barcode_input: cx.new(|cx| InputState::new(window, cx).placeholder("条码数据…")),
            density: cx.new(|_cx| {
                SliderState::new()
                    .min(1.0)
                    .max(10.0)
                    .step(1.0)
                    .default_value(3.0)
            }),
            speed: cx.new(|_cx| {
                SliderState::new()
                    .min(0.0)
                    .max(1.0)
                    .step(1.0)
                    .default_value(1.0)
            }),
            quantity: cx.new(|_cx| {
                SliderState::new()
                    .min(1.0)
                    .max(10.0)
                    .step(1.0)
                    .default_value(1.0)
            }),
            post_idx: 0,
            preview: None,
            host_input: cx
                .new(|cx| InputState::new(window, cx).default_value(cfg.server.host.to_string())),
            port_input: cx
                .new(|cx| InputState::new(window, cx).default_value(cfg.server.port.to_string())),
            state,
            server,
            config_path,
            tab: Tab::Device,
            transport: TransportKind::Bt,
            paper_idx: 1,
            direction: DEFAULT_PAPER_SIZES[1].direction,
            content_type: ContentType::Text,
            jobs: Vec::new(),
        };
        hs.density.update(cx, |s, cx| {
            s.set_value(printer_cfg.density as f32, window, cx)
        });
        hs.speed.update(cx, |s, cx| {
            s.set_value(printer_cfg.speed as f32, window, cx)
        });

        // Poll shared state and refresh the view.
        cx.spawn_in(window, async move |this, window| {
            loop {
                window
                    .background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
                let alive = this
                    .update_in(window, |view, _window, cx| {
                        view.jobs = view.state.jobs.list();
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
        hs
    }

    // --- actions -------------------------------------------------------------

    fn connect_btn(&mut self) {
        let kind = self.transport;
        let printer = self.state.printer.clone();
        self.state.runtime.spawn(async move {
            if let Err(e) = printer.connect(kind, None).await {
                let status = printer.shared_status();
                let mut s = status.write();
                s.state = ConnectionState::Error;
                s.error = Some(e.to_string());
            }
        });
    }

    fn disconnect_btn(&mut self) {
        let printer = self.state.printer.clone();
        self.state
            .runtime
            .spawn(async move { printer.disconnect().await });
    }

    fn refresh_btn(&mut self) {
        let printer = self.state.printer.clone();
        self.state.runtime.spawn(async move {
            if let Err(e) = printer.fetch_info().await {
                log::warn!("fetch_info failed: {e}");
                let status = printer.shared_status();
                let mut s = status.write();
                s.error = Some(e.to_string());
            }
        });
    }

    fn print_btn(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let content = self.build_content(cx)?;
        let params = self.build_params(cx);
        let cfg = self.state.config.read().clone();
        let paper = DEFAULT_PAPER_SIZES[self.paper_idx];
        let spec = LabelSpec {
            width_mm: paper.width_mm as f32,
            height_mm: paper.height_mm as f32,
            direction: self.direction,
            dpmm: cfg.printer.effective_dpmm(),
        };
        let req = PrintRequest {
            content,
            params,
            spec,
        };
        let jobs = self.state.jobs.clone();
        self.state.runtime.spawn(async move {
            match jobs.enqueue(req).await {
                Ok(id) => log::info!("job {id} queued"),
                Err(e) => log::warn!("enqueue failed: {e}"),
            }
        });
        window.push_notification("打印任务已加入队列", cx);
        Ok(())
    }

    fn cancel_btn(&mut self) {
        if let Some(job) = self.jobs.iter().find(|j| !j.status.is_terminal()) {
            let id = job.id.clone();
            self.state.jobs.cancel(&id);
        }
    }

    fn build_content(&mut self, cx: &mut Context<Self>) -> Result<Content> {
        let content = match self.content_type {
            ContentType::Text => {
                let text = self.text_input.read(cx).value().to_string();
                if text.trim().is_empty() {
                    return Err(niimblue_core::error::Error::InvalidInput(
                        "文本内容为空".into(),
                    ));
                }
                Content::Text(TextContent {
                    text,
                    size_mm: self.font_mm.read(cx).value().start(),
                    ..Default::default()
                })
            }
            ContentType::Qr => {
                let data = self.qr_input.read(cx).value().to_string();
                if data.trim().is_empty() {
                    return Err(niimblue_core::error::Error::InvalidInput(
                        "二维码内容为空".into(),
                    ));
                }
                Content::Qr(QrContent {
                    data,
                    ..Default::default()
                })
            }
            ContentType::Barcode => {
                let data = self.barcode_input.read(cx).value().to_string();
                if data.trim().is_empty() {
                    return Err(niimblue_core::error::Error::InvalidInput(
                        "条码数据为空".into(),
                    ));
                }
                Content::Barcode(BarcodeContent {
                    data,
                    kind: BARCODE_KINDS[self.barcode_kind].1,
                    ..Default::default()
                })
            }
        };
        Ok(content)
    }

    fn build_params(&mut self, cx: &mut Context<Self>) -> PrintParams {
        PrintParams {
            density: (self.density.read(cx).value().start().round() as u8).clamp(1, 20),
            speed: (self.speed.read(cx).value().start().round() as u8) & 1,
            quantity: (self.quantity.read(cx).value().start().round() as u32).clamp(1, 100),
            post_process: POST_PROCESS_LABELS[self.post_idx].1,
        }
    }

    /// Persist the current config to disk (best effort).
    fn save_config(&self) {
        let config = self.state.config.read().clone();
        if let Err(e) = config.save(&self.config_path) {
            log::warn!("saving config failed: {e}");
        }
    }

    /// Apply host/port as typed in the UI: persist them to the config file
    /// (the UI owns the config write path) and restart the server with the
    /// given values — the server itself never reads the config.
    fn apply_server_config(&self, host: &str, port: u16) -> Result<()> {
        {
            let mut cfg = self.state.config.write();
            cfg.server.host = host.to_string();
            cfg.server.port = port;
        }
        self.save_config();
        let server = self.server.clone();
        if server.is_running() {
            server.stop();
        }
        server.start(host, port)
    }

    // --- preview -------------------------------------------------------------

    /// The inputs that change the preview pixels, as one string. Kept coarse
    /// (rounded slider values) so typing does not re-rasterize the whole label
    /// for nothing.
    fn preview_key(&self, cx: &mut Context<Self>) -> String {
        let paper = DEFAULT_PAPER_SIZES[self.paper_idx];
        format!(
            "{:?}|{:.1}|{}|{}|{}|{:?}|{:.1}|{:.1}|{:.0}x{:.0}|{:.1}",
            self.content_type,
            self.font_mm.read(cx).value().start(),
            self.text_input.read(cx).value().clone(),
            self.qr_input.read(cx).value().clone(),
            self.barcode_input.read(cx).value().clone(),
            self.barcode_kind,
            self.density.read(cx).value().start(),
            self.speed.read(cx).value().start(),
            paper.width_mm,
            paper.height_mm,
            self.state.config.read().printer.effective_dpmm(),
        )
    }

    fn ensure_preview(&mut self, cx: &mut Context<Self>) {
        let key = self.preview_key(cx);
        if self.preview.as_ref().is_some_and(|p| p.key == key) {
            return;
        }
        let cfg = self.state.config.read().clone();
        let paper = DEFAULT_PAPER_SIZES[self.paper_idx];
        let spec = LabelSpec {
            width_mm: paper.width_mm as f32,
            height_mm: paper.height_mm as f32,
            direction: self.direction,
            dpmm: cfg.printer.effective_dpmm(),
        };
        let result = self
            .build_content(cx)
            .and_then(|content| preview_png(&content, &spec));
        self.preview = Some(Preview {
            key,
            png: result.as_ref().ok().cloned(),
            error: result.err().map(|e| e.to_string()),
        });
    }

    /// The label bitmap as a GPUI image, scaled to fit the preview pane.
    /// Falls back to a hint while there is no valid content yet.
    fn label_bitmap(&self, dots_w: f32, dots_h: f32, scale: f32, theme: &Theme) -> Div {
        let mut bitmap = div();
        match self.preview.as_ref().and_then(|p| p.png.clone()) {
            Some(png) => {
                let image = Arc::new(Image::from_bytes(ImageFormat::Png, png));
                let source = ImageSource::Custom(Arc::new(move |window, cx| {
                    image.clone().use_render_image(window, cx).map(Ok)
                }));
                bitmap = bitmap.child(img(source).w(px(dots_w * scale)).h(px(dots_h * scale)));
            }
            None => {
                let hint = self
                    .preview
                    .as_ref()
                    .and_then(|p| p.error.clone())
                    .unwrap_or_else(|| "输入内容后预览".to_string());
                bitmap = bitmap
                    .child(
                        v_flex()
                            .gap_2()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(IconName::File)
                                    .size(px(28.))
                                    .text_color(theme.muted_foreground),
                            )
                            .child(
                                Label::new(hint)
                                    .text_sm()
                                    .text_color(theme.muted_foreground),
                            ),
                    )
                    .text_color(theme.muted_foreground);
            }
        }
        bitmap
    }
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let device = self.state.printer.status();
        let theme = cx.theme().clone();

        // Responsive breakpoints (window pixels).
        let width = window.viewport_size().width.as_f32();
        let compact_rail = width < 1040.0;
        let stacked_print = width < 1120.0;
        let wide_content = width >= 1440.0;

        // The gpui-component `Root` wraps the view in `window_border()` — an
        // auto-sized root element — so percentage heights (`.size_full()`) do
        // not resolve against the window: the tree grows to its content and
        // the window clips the overflow instead of the scroll container
        // seeing it. Pin the root to the real viewport so the flex chain
        // below gets a definite height (and the content area scrolls).
        v_flex()
            .w(px(window.viewport_size().width.as_f32()))
            .h(px(window.viewport_size().height.as_f32()))
            .child(
                TitleBar::new().child(
                    h_flex()
                        .w_full()
                        .px_3()
                        .h(px(44.))
                        .items_center()
                        .justify_between()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(logo(px(16.), &theme))
                                .child(
                                    Label::new("niimblue-rs")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(div().h(px(14.)).w_px().bg(theme.border))
                                .child(
                                    Label::new("NIIMBOT 标签打印")
                                        .text_xs()
                                        .text_color(theme.muted_foreground),
                                ),
                        )
                        .child(status_pill(device.state, &theme)),
                ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.render_sidebar(compact_rail, &theme, cx))
                    .child(
                        div()
                            .id("content-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .bg(theme.background)
                            .child(match self.tab {
                                Tab::Device => {
                                    self.render_device(device.clone(), &theme, wide_content, cx)
                                }
                                Tab::Print => {
                                    self.render_print(device.clone(), &theme, stacked_print, cx)
                                }
                                Tab::Server => self.render_server(&theme, wide_content, cx),
                            }),
                    ),
            )
    }
}

impl Home {
    fn render_sidebar(&self, compact: bool, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let running = self.server.is_running();
        let addr = self.server.addr();

        let nav = |id: &'static str,
                   icon: IconName,
                   label: &'static str,
                   active: bool,
                   tab: Tab,
                   compact: bool| {
            let selected_bg = Hsla {
                h: theme.primary.h,
                s: theme.primary.s,
                l: theme.primary.l,
                a: 0.14,
            };
            div()
                .id(id)
                .cursor_pointer()
                .h(px(36.))
                .w_full()
                .rounded(px(8.))
                .px_2()
                .relative()
                .flex()
                .gap_2()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme.muted))
                .when(active, |el| {
                    el.bg(selected_bg).child(
                        div()
                            .absolute()
                            .left(px(4.))
                            .w(px(3.))
                            .h(px(14.))
                            .rounded_full()
                            .bg(theme.primary),
                    )
                })
                .child(Icon::new(icon).size(px(16.)))
                .when(!compact, |el| {
                    el.child(Label::new(label).text_sm().text_color(if active {
                        theme.primary
                    } else {
                        theme.foreground
                    }))
                })
                .when(!compact, |el| el.justify_start())
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.tab = tab;
                    cx.notify();
                }))
        };

        let sidebar = v_flex()
            .bg(theme.popover)
            .border_r_1()
            .border_color(theme.border)
            .h_full();

        if compact {
            return sidebar
                .w(px(64.))
                .py_3()
                .gap_3()
                .child(logo(px(28.), theme).w_full().flex().justify_center())
                .child(
                    v_flex()
                        .gap_1()
                        .child(nav(
                            "nav-device",
                            IconName::LayoutDashboard,
                            "设备",
                            self.tab == Tab::Device,
                            Tab::Device,
                            true,
                        ))
                        .child(nav(
                            "nav-print",
                            IconName::File,
                            "打印",
                            self.tab == Tab::Print,
                            Tab::Print,
                            true,
                        ))
                        .child(nav(
                            "nav-server",
                            IconName::Globe,
                            "服务器",
                            self.tab == Tab::Server,
                            Tab::Server,
                            true,
                        )),
                )
                .child(div().flex_1())
                .child(div().w_full().flex().justify_center().child(
                    div().size(px(10.)).rounded_full().bg(if running {
                        gpui::green()
                    } else {
                        theme.muted_foreground
                    }),
                ))
                .child(theme_toggle_btn(true, self.theme_mode, theme, cx));
        }

        sidebar
            .w(px(208.))
            .p_2()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .px_1()
                    .pt_1()
                    .child(logo(px(26.), theme))
                    .child(
                        v_flex()
                            .gap_0()
                            .child(
                                Label::new("NIIMBOT")
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                Label::new("桌面打印工具")
                                    .text_xs()
                                    .text_color(theme.muted_foreground),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new("导航")
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .px_1(),
                    )
                    .child(nav(
                        "nav-device",
                        IconName::LayoutDashboard,
                        "设备",
                        self.tab == Tab::Device,
                        Tab::Device,
                        false,
                    ))
                    .child(nav(
                        "nav-print",
                        IconName::File,
                        "打印",
                        self.tab == Tab::Print,
                        Tab::Print,
                        false,
                    ))
                    .child(nav(
                        "nav-server",
                        IconName::Globe,
                        "服务器",
                        self.tab == Tab::Server,
                        Tab::Server,
                        false,
                    )),
            )
            .child(div().flex_1())
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .rounded(px(8.))
                            .bg(Hsla {
                                h: theme.muted.h,
                                s: theme.muted.s,
                                l: theme.muted.l,
                                a: 0.4,
                            })
                            .p_2p5()
                            .gap_1_5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().size(px(7.)).rounded_full().bg(if running {
                                        gpui::green()
                                    } else {
                                        theme.muted_foreground
                                    }))
                                    .child(
                                        Label::new(if running {
                                            "HTTP 服务运行中"
                                        } else {
                                            "HTTP 服务已停止"
                                        })
                                        .text_sm()
                                        .text_color(
                                            if running {
                                                gpui::green()
                                            } else {
                                                theme.foreground
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                Label::new(
                                    addr.map(|a| format!("http://{a}"))
                                        .unwrap_or_else(|| "配置后启动".into()),
                                )
                                .text_xs()
                                .text_color(theme.muted_foreground),
                            ),
                    )
                    .child(theme_toggle_btn(false, self.theme_mode, theme, cx)),
            )
    }

    fn render_device(
        &mut self,
        device: niimblue_core::model::DeviceStatus,
        theme: &Theme,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let connected = device.state == ConnectionState::Connected;
        let name = device
            .name
            .as_deref()
            .unwrap_or("-")
            .split_whitespace()
            .next()
            .unwrap_or("-")
            .to_string();
        let model = device.info.model.clone();
        let model_id = device
            .info
            .model_id
            .map_or_else(|| "-".into(), |v| v.to_string());
        let charge = device
            .heartbeat
            .charge_level
            .map_or_else(|| "-".into(), |v| format!("{v}%"));
        let sw = device
            .info
            .software_version
            .clone()
            .unwrap_or_else(|| "-".into());
        let hw = device
            .info
            .hardware_version
            .clone()
            .unwrap_or_else(|| "-".into());
        let serial = device
            .info
            .serial_number
            .clone()
            .unwrap_or_else(|| "-".into());
        let transport_name = device
            .transport
            .map_or_else(|| "未连接传输".to_string(), |t| t_name(t).to_string());

        v_flex()
            .w_full()
            .gap_5()
            .p_6()
            .items_start()
            .child(page_header(
                "设备",
                "连接与状态",
                "连接 NIIMBOT 打印机,查看运行状态",
                theme,
            ))
            .child(
                card("设备信息", status_pill(device.state, theme), theme)
                    .child(
                        DescriptionList::new()
                            // More columns on wide windows so the table
                            // stretches instead of leaving dead space.
                            .columns(if wide { 4 } else { 2 })
                            .label_width(px(104.))
                            .item("连接名", name, 1)
                            .item("型号", model, 1)
                            .item("型号 ID", model_id, 1)
                            .item("电量", charge, 1)
                            .item("软件版本", sw, 1)
                            .item("硬件版本", hw, 1)
                            .item("传输方式", transport_name, 1)
                            .item("序列号", serial, 1),
                    )
                    .when(device.error.is_some(), |card| {
                        // Keep the borrow alive inside the closure by
                        // cloning the message first.
                        let msg = device.error.clone().unwrap_or_default();
                        card.child(
                            h_flex()
                                .gap_2()
                                .items_start()
                                .rounded(px(8.))
                                .px_2_5()
                                .py_2()
                                .bg(Hsla {
                                    h: gpui::red().h,
                                    s: gpui::red().s,
                                    l: gpui::red().l,
                                    a: 0.12,
                                })
                                .child(Icon::new(IconName::TriangleAlert).size(px(14.)))
                                .child(
                                    Label::new(format!("错误: {msg}"))
                                        .text_sm()
                                        .text_color(gpui::red()),
                                ),
                        )
                    }),
            )
            .child(
                card("连接操作", div(), theme)
                    .child(
                        h_flex()
                            .w_full()
                            .gap_3()
                            .items_center()
                            .child(
                                tab_bar(
                                    "transport-tabs",
                                    self.transport as usize,
                                    true,
                                    theme,
                                    cx,
                                    |view, idx| {
                                        view.transport = if idx == 1 {
                                            TransportKind::Serial
                                        } else {
                                            TransportKind::Bt
                                        };
                                    },
                                )
                                .children(vec![
                                    TabC::new().label("蓝牙"),
                                    TabC::new().label("USB 串口"),
                                ]),
                            )
                            .child(div().flex_1())
                            .child(
                                Btn::new("connect")
                                    .primary()
                                    .label("连接打印机")
                                    .disabled(
                                        matches!(device.state, ConnectionState::Connecting)
                                            || connected,
                                    )
                                    .on_click(cx.listener(|view, _, _, _cx| {
                                        view.connect_btn();
                                    })),
                            ),
                    )
                    .child(Divider::horizontal())
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(
                                Btn::new("refresh")
                                    .ghost()
                                    .label("刷新信息")
                                    .disabled(matches!(device.state, ConnectionState::Connecting))
                                    .on_click(cx.listener(|view, _, _, _cx| {
                                        view.refresh_btn();
                                    })),
                            )
                            .child(
                                Btn::new("disconnect")
                                    .ghost()
                                    .label("断开连接")
                                    .disabled(matches!(device.state, ConnectionState::Connected))
                                    .on_click(cx.listener(|view, _, _, _cx| {
                                        view.disconnect_btn();
                                    })),
                            )
                            .child(div().flex_1())
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().size(px(7.)).rounded_full().bg(if connected {
                                        gpui::green()
                                    } else if device.state == ConnectionState::Connecting {
                                        gpui::yellow()
                                    } else if device.state == ConnectionState::Error {
                                        gpui::red()
                                    } else {
                                        theme.muted_foreground
                                    }))
                                    .child(
                                        Label::new(
                                            if device.state == ConnectionState::Connecting {
                                                "正在连接…"
                                            } else if connected {
                                                "打印机就绪"
                                            } else {
                                                "等待连接"
                                            },
                                        )
                                        .text_sm()
                                        .text_color(theme.muted_foreground),
                                    ),
                            ),
                    ),
            )
    }

    fn render_print(
        &mut self,
        device: niimblue_core::model::DeviceStatus,
        theme: &Theme,
        stacked: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let connected = device.state == ConnectionState::Connected;
        let printing = self.jobs.iter().any(|j| j.status == JobStatus::Printing);

        self.ensure_preview(cx);
        let cfg = self.state.config.read().clone();
        let paper = DEFAULT_PAPER_SIZES[self.paper_idx];
        let dpmm = cfg.printer.effective_dpmm();

        let content_body: Div = match self.content_type {
            ContentType::Text => v_flex()
                .gap_3()
                .child(Input::new(&self.text_input).w_full())
                .child(param_row(
                    "字号",
                    Slider::new(&self.font_mm).flex_1(),
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(value_chip(
                            format_value(self.font_mm.read(cx).value().start()),
                            theme,
                        ))
                        .child(
                            Label::new("mm")
                                .text_sm()
                                .text_color(theme.muted_foreground),
                        ),
                    theme,
                )),
            ContentType::Qr => v_flex().gap_3().child(Input::new(&self.qr_input).w_full()),
            ContentType::Barcode => v_flex()
                .gap_3()
                .child(param_row(
                    "类型",
                    div().flex_1().flex().flex_wrap().gap_1().children(
                        BARCODE_KINDS.iter().enumerate().map(|(i, (label, _))| {
                            Btn::new(ElementId::named_usize("barcode-kind", i))
                                .label(*label)
                                .small()
                                .ghost()
                                .selected(i == self.barcode_kind)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.barcode_kind = i;
                                    cx.notify();
                                }))
                        }),
                    ),
                    div(),
                    theme,
                ))
                .child(Input::new(&self.barcode_input).w_full()),
        };

        // Scale the rasterized bitmap down to fit the preview pane.
        let dots_w = (paper.width_mm as f32 * dpmm).round();
        let dots_h = (paper.height_mm as f32 * dpmm).round();
        let scale = (210.0 / dots_w).min(150.0 / dots_h).min(3.0);

        let left_column = v_flex()
            .w(px(440.))
            .gap_4()
            .child(
                card(
                    "内容",
                    tab_bar(
                        "content-type",
                        self.content_type as usize,
                        true,
                        theme,
                        cx,
                        |view, idx| {
                            view.content_type = match idx {
                                1 => ContentType::Qr,
                                2 => ContentType::Barcode,
                                _ => ContentType::Text,
                            };
                        },
                    )
                    .children(vec![
                        TabC::new().label("文本"),
                        TabC::new().label("二维码"),
                        TabC::new().label("条码"),
                    ]),
                    theme,
                )
                .child(content_body),
            )
            .child(
                card("纸张与参数", div(), theme)
                    .child(param_row(
                        "纸张",
                        tab_bar(
                            "paper-tabs",
                            self.paper_idx,
                            false,
                            theme,
                            cx,
                            |view, idx| {
                                view.paper_idx = idx;
                            },
                        )
                        .children(
                            DEFAULT_PAPER_SIZES
                                .iter()
                                .map(|p| {
                                    TabC::new().label(format!("{}×{} mm", p.width_mm, p.height_mm))
                                })
                                .collect::<Vec<TabC>>(),
                        ),
                        div(),
                        theme,
                    ))
                    .child(param_row(
                        "方向",
                        tab_bar(
                            "direction-tabs",
                            match self.direction {
                                PrintDirection::Left => 0,
                                PrintDirection::Top => 1,
                            },
                            false,
                            theme,
                            cx,
                            |view, idx| {
                                view.direction = if idx == 1 {
                                    PrintDirection::Top
                                } else {
                                    PrintDirection::Left
                                };
                            },
                        )
                        .children(vec![TabC::new().label("横向"), TabC::new().label("竖向")]),
                        chip(format!("{dpmm:.1} dots/mm"), theme),
                        theme,
                    ))
                    .child(Divider::horizontal())
                    .child(slider_row(cx, "浓度", &self.density, theme))
                    .child(slider_row(cx, "速度", &self.speed, theme))
                    .child(slider_row(cx, "份数", &self.quantity, theme))
                    .child(Divider::horizontal())
                    .child(
                        Label::new("图片后处理")
                            .text_xs()
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        div().flex().flex_wrap().gap_1().children(
                            POST_PROCESS_LABELS
                                .iter()
                                .enumerate()
                                .map(|(i, (label, _))| {
                                    Btn::new(ElementId::named_usize("post-process", i))
                                        .label(*label)
                                        .small()
                                        .ghost()
                                        .selected(i == self.post_idx)
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.post_idx = i;
                                            cx.notify();
                                        }))
                                }),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        Btn::new("print")
                            .primary()
                            .large()
                            .flex_1()
                            .label(if printing {
                                "打印中…"
                            } else {
                                "打印标签"
                            })
                            .disabled(!connected || printing)
                            .on_click(cx.listener(|view, _, window, cx| {
                                if let Err(e) = view.print_btn(window, cx) {
                                    window.push_notification(e.to_string(), cx);
                                }
                            })),
                    )
                    .child(
                        Btn::new("cancel-print")
                            .ghost()
                            .label("取消")
                            .disabled(!printing)
                            .on_click(cx.listener(|view, _, _, _cx| {
                                view.cancel_btn();
                            })),
                    ),
            )
            .child(card("任务", div(), theme).child(if self.jobs.is_empty() {
                div().child(
                    Label::new("暂无任务")
                        .text_sm()
                        .text_color(theme.muted_foreground),
                )
            } else {
                div().child(
                    v_flex()
                        .gap_3()
                        .children(self.jobs.iter().take(8).map(|job| job_row(job, theme))),
                )
            }));

        let right_column = v_flex()
            .flex_1()
            .gap_3()
            .child(
                card("预览", div(), theme)
                    .child(
                        div()
                            .w_full()
                            .h(px(190.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .p_3()
                            .bg(theme.muted)
                            .rounded(theme.radius)
                            .child(self.label_bitmap(dots_w, dots_h, scale, theme)),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(chip(
                                format!("{}×{} mm", paper.width_mm, paper.height_mm),
                                theme,
                            ))
                            .child(chip(direction_text(paper.direction), theme))
                            .child(chip(format!("{dpmm:.1} dots/mm"), theme)),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().size(px(7.)).rounded_full().bg(if connected {
                        gpui::green()
                    } else {
                        theme.muted_foreground
                    }))
                    .child(
                        Label::new(if connected {
                            "打印机在线,可以直接打印"
                        } else {
                            "先到「设备」页连接打印机再打印"
                        })
                        .text_sm()
                        .text_color(theme.muted_foreground),
                    ),
            );

        v_flex()
            .w_full()
            .gap_5()
            .p_6()
            .items_start()
            .child(page_header(
                "打印",
                "标签设计",
                "编辑内容与参数,预览无误后开始打印",
                theme,
            ))
            .child(if stacked {
                v_flex()
                    .w_full()
                    .gap_4()
                    .child(left_column.w_full())
                    .child(right_column)
            } else {
                h_flex()
                    .w_full()
                    .gap_5()
                    .items_start()
                    .child(left_column)
                    .child(right_column)
            })
    }

    fn render_server(&mut self, theme: &Theme, wide: bool, cx: &mut Context<Self>) -> Div {
        let server = self.server.clone();
        let running = server.is_running();
        let addr = server.addr();
        let cfg = self.state.config.read().clone();

        // The two lower cards sit side by side on wide windows so the page
        // stretches instead of leaving dead space; stacked otherwise.
        let listen_card = card("监听配置", div(), theme)
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        Label::new("地址")
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .w(px(56.)),
                    )
                    .child(Input::new(&self.host_input).w(px(160.)))
                    .child(div().flex_1())
                    .child(
                        Label::new("端口")
                            .text_sm()
                            .text_color(theme.muted_foreground),
                    )
                    .child(Input::new(&self.port_input).w(px(90.)))
                    .child(
                        Btn::new("apply-server")
                            .primary()
                            .label("保存并应用")
                            .on_click(cx.listener(|view, _, window, cx| {
                                let host = view.host_input.read(cx).value().to_string();
                                let port: u16 =
                                    view.port_input.read(cx).value().parse().unwrap_or(8080);
                                if let Err(e) = view.apply_server_config(&host, port) {
                                    window.push_notification(format!("失败: {e}"), cx);
                                } else {
                                    window.push_notification("配置已保存并应用", cx);
                                }
                            })),
                    ),
            )
            .child(
                Label::new(format!("配置文件: {}", self.config_path.display()))
                    .text_xs()
                    .text_color(theme.muted_foreground),
            );
        let autostart_card = card("启动行为", div(), theme).child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    Switch::new("autostart-switch")
                        .checked(cfg.server.auto_start)
                        .on_click(cx.listener(move |view, enabled, _, _| {
                            {
                                let mut cfg = view.state.config.write();
                                cfg.server.auto_start = *enabled;
                            }
                            view.save_config();
                        })),
                )
                .child(Label::new("启动应用时自动开启 HTTP 服务").text_sm()),
        );

        v_flex()
            .w_full()
            .gap_5()
            .p_6()
            .items_start()
            .child(page_header(
                "服务器",
                "网络打印",
                "让手机、平板和另一台电脑通过 HTTP 调用打印",
                theme,
            ))
            .child(
                card(
                    "HTTP 服务",
                    Switch::new("server-switch")
                        .checked(running)
                        .on_click(cx.listener(move |view, enabled, window, cx| {
                            if *enabled {
                                let (host, port) = {
                                    let cfg = view.state.config.read();
                                    (cfg.server.host.clone(), cfg.server.port)
                                };
                                match view.server.clone().start(&host, port) {
                                    Ok(()) => {
                                        window.push_notification("HTTP 服务已启动", cx);
                                    }
                                    Err(e) => {
                                        window.push_notification(format!("启动失败: {e}"), cx);
                                    }
                                }
                            } else {
                                view.server.clone().stop();
                                window.push_notification("HTTP 服务已停止", cx);
                            }
                        })),
                    theme,
                )
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .child(div().size(px(12.)).rounded_full().bg(if running {
                            gpui::green()
                        } else {
                            theme.muted_foreground
                        }))
                        .child(
                            Label::new(if running { "运行中" } else { "已停止" })
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(div().flex_1())
                        .child(addr.map_or_else(
                            || div(),
                            |a| {
                                h_flex()
                                    .gap_1_5()
                                    .items_center()
                                    .child(chip(a.to_string(), theme))
                                    .child(
                                        Label::new(format!("http://{}", a.ip()))
                                            .text_xs()
                                            .text_color(theme.muted_foreground),
                                    )
                            },
                        )),
                )
                .child(Divider::horizontal())
                .child(
                    v_flex()
                        .gap_2()
                        .child(if server.display_urls().is_empty() {
                            div().child(
                                Label::new("启动服务后这里会列出局域网访问地址")
                                    .text_xs()
                                    .text_color(theme.muted_foreground),
                            )
                        } else {
                            div().child(h_flex().gap_2().flex_wrap().children(
                                server.display_urls().iter().map(|u| {
                                    h_flex()
                                        .gap_1_5()
                                        .items_center()
                                        .px_2()
                                        .py_1()
                                        .rounded(px(6.))
                                        .bg(theme.muted)
                                        .child(Icon::new(IconName::Globe).size(px(12.)))
                                        .child(
                                            Label::new(u.clone())
                                                .text_sm()
                                                .text_color(theme.foreground),
                                        )
                                }),
                            ))
                        })
                        .child(
                            Label::new("同一局域网内的设备访问以上地址即可调用打印接口")
                                .text_xs()
                                .text_color(theme.muted_foreground),
                        ),
                ),
            )
            .child(div().child(if wide {
                h_flex()
                    .w_full()
                    .gap_4()
                    .items_start()
                    .child(listen_card.flex_1())
                    .child(autostart_card.w(px(320.)))
            } else {
                v_flex()
                    .w_full()
                    .gap_4()
                    .child(listen_card)
                    .child(autostart_card)
            }))
    }
}

// --- helpers ----------------------------------------------------------------

fn logo(size: gpui::Pixels, theme: &Theme) -> Div {
    div()
        .size(size)
        .rounded(px(size.as_f32() * 0.28))
        .bg(theme.primary)
        .flex()
        .items_center()
        .justify_center()
        .child(
            Label::new("N")
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(theme.primary_foreground),
        )
}

fn theme_toggle_btn(
    compact: bool,
    mode: ThemeMode,
    _theme: &Theme,
    cx: &mut Context<Home>,
) -> impl IntoElement {
    if compact {
        Btn::new("theme-toggle")
            .icon(if mode.is_dark() {
                IconName::Sun
            } else {
                IconName::Moon
            })
            .ghost()
            .small()
            .w_full()
            .justify_center()
            .on_click(cx.listener(|view, _, window, cx| {
                let next = if view.theme_mode.is_dark() {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                };
                view.theme_mode = next;
                Theme::change(next, Some(window), cx);
                cx.notify();
            }))
    } else {
        Btn::new("theme-toggle")
            .icon(if mode.is_dark() {
                IconName::Sun
            } else {
                IconName::Moon
            })
            .label(if mode.is_dark() {
                "浅色模式"
            } else {
                "深色模式"
            })
            .ghost()
            .small()
            .w_full()
            .on_click(cx.listener(|view, _, window, cx| {
                let next = if view.theme_mode.is_dark() {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                };
                view.theme_mode = next;
                Theme::change(next, Some(window), cx);
                cx.notify();
            }))
    }
}

fn page_header(eyebrow: &str, title: &str, subtitle: &str, theme: &Theme) -> Div {
    v_flex()
        .gap_1()
        .child(
            Label::new(eyebrow.to_string())
                .text_xs()
                .text_color(theme.primary),
        )
        .child(
            Label::new(title.to_string())
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            Label::new(subtitle.to_string())
                .text_sm()
                .text_color(theme.muted_foreground),
        )
}

fn card(title: &str, right: impl IntoElement, theme: &Theme) -> GroupBox {
    GroupBox::new()
        .with_variant(GroupBoxVariant::Fill)
        .gap_3()
        .title(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    Label::new(title.to_string())
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground),
                )
                .child(right),
        )
}

/// TabBar with the given tabs; notifies the view on selection.
fn tab_bar(
    id: &'static str,
    selected: usize,
    segmented: bool,
    _theme: &Theme,
    cx: &mut Context<Home>,
    on_select: impl Fn(&mut Home, usize) + 'static,
) -> TabBar {
    let entity = cx.entity();
    let bar = TabBar::new(id).small().selected_index(selected);
    let bar = if segmented {
        bar.segmented()
    } else {
        bar.pill()
    };
    bar.on_click(move |idx, _window, cx| {
        entity.update(cx, |view, cx| {
            on_select(view, *idx);
            cx.notify();
        });
    })
}

/// One aligned parameter row: fixed-width label + flexible control + optional
/// right-hand value. The 56px label column is shared by every row in the app,
/// so columns line up across cards.
fn param_row(
    label: &str,
    control: impl IntoElement,
    right: impl IntoElement,
    theme: &Theme,
) -> Div {
    h_flex()
        .w_full()
        .gap_2()
        .items_center()
        .child(
            Label::new(label.to_string())
                .text_sm()
                .text_color(theme.muted_foreground)
                .w(px(56.))
                .flex_shrink_0(),
        )
        .child(control)
        .child(right)
}

/// Status pill with a colored dot + tinted background.
fn status_pill(state: ConnectionState, theme: &Theme) -> Div {
    let (text, color) = match state {
        ConnectionState::Connected => ("已连接", gpui::green()),
        ConnectionState::Connecting => ("连接中", gpui::yellow()),
        ConnectionState::Error => ("错误", gpui::red()),
        ConnectionState::Disconnected => ("未连接", theme.muted_foreground),
    };
    tinted_pill(text, color)
}

fn tinted_pill(text: &str, color: Hsla) -> Div {
    let bg = Hsla {
        h: color.h,
        s: color.s,
        l: color.l,
        a: 0.16,
    };
    h_flex()
        .gap_2()
        .items_center()
        .px_2()
        .h(px(24.))
        .rounded_full()
        .bg(bg)
        .child(div().size(px(6.)).rounded_full().bg(color))
        .child(Label::new(text.to_string()).text_sm().text_color(color))
}

fn chip(text: impl Into<String>, theme: &Theme) -> Div {
    div()
        .px_2()
        .h(px(22.))
        .rounded(px(6.))
        .bg(theme.muted)
        .flex()
        .items_center()
        .child(
            Label::new(text.into())
                .text_sm()
                .text_color(theme.foreground),
        )
}

fn slider_row(
    cx: &mut Context<Home>,
    label: &str,
    state: &Entity<SliderState>,
    theme: &Theme,
) -> Div {
    param_row(
        label,
        Slider::new(state).flex_1(),
        value_chip(format_value(state.read(cx).value().start()), theme),
        theme,
    )
}

fn value_chip(value: String, theme: &Theme) -> Div {
    div()
        .min_w(px(44.))
        .h(px(22.))
        .px_1()
        .rounded_sm()
        .bg(theme.muted)
        .flex()
        .items_center()
        .justify_center()
        .child(Label::new(value).text_sm())
}

fn format_value(v: f32) -> String {
    if (v - v.round()).abs() < 0.001 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.1}")
    }
}

fn job_row(job: &niimblue_core::model::Job, theme: &Theme) -> Div {
    let (status, color) = match job.status {
        JobStatus::Done => ("完成", theme.muted_foreground),
        JobStatus::Printing => ("打印中", theme.primary),
        JobStatus::Feeding => ("进纸中", gpui::yellow()),
        JobStatus::Queued => ("排队中", theme.muted_foreground),
        JobStatus::Failed => ("失败", gpui::red()),
        JobStatus::Cancelled => ("已取消", theme.muted_foreground),
    };
    let short = job.id.chars().take(8).collect::<String>();
    let pct = job.progress.clamp(0.0, 1.0) * 120.0;

    v_flex()
        .gap_1()
        .w_full()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    Label::new(short)
                        .text_sm()
                        .text_color(theme.muted_foreground),
                )
                .child(div().flex_1())
                .child(
                    Label::new(format!("×{}", job.quantity))
                        .text_sm()
                        .text_color(theme.muted_foreground),
                )
                .child(
                    h_flex()
                        .gap_1_5()
                        .items_center()
                        .child(div().size(px(6.)).rounded_full().bg(color))
                        .child(Label::new(status).text_sm().text_color(color)),
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .w(px(120.))
                        .h(px(4.))
                        .rounded_full()
                        .bg(theme.muted)
                        .child(div().w(px(pct)).h_full().rounded_full().bg(theme.primary)),
                )
                .child(job.error.as_ref().map_or_else(div, |e| {
                    div().child(Label::new(e.to_string()).text_xs().text_color(gpui::red()))
                })),
        )
}

fn direction_text(direction: PrintDirection) -> &'static str {
    match direction {
        PrintDirection::Left => "横向",
        PrintDirection::Top => "竖向",
    }
}

fn t_name(t: TransportKind) -> &'static str {
    match t {
        TransportKind::Bt => "蓝牙",
        TransportKind::Serial => "USB 串口",
    }
}
