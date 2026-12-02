//! 托盘图标示例：左键弹出应用自己的菜单，右键弹出系统原生菜单。
//! `cargo run` 打开窗口，并在菜单栏放一个图标。

#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use rune::{AppSpec, Cx, El, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx, Waker, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Menu, MenuItem};
use rune_theme_opencode::icons as ic;

/// 托盘事件先扔进这个队列，`poll` 再取出来处理
type Events = Arc<Mutex<Vec<TrayEvent>>>;

struct App {
    tray: Option<Tray>,          // 托盘图标；drop 掉图标就消失
    events: Option<Events>,      // 图标线程和 UI 线程之间的信箱
    tray_error: Option<String>,  // 有些环境没有托盘宿主，启动失败时记下来
    left_open: bool,             // 应用自己的菜单是否展开
    paused: bool,                // 原生菜单里的勾选项
    log: Vec<String>,            // 最近几条事件
}

impl Default for App {
    fn default() -> Self {
        App {
            tray: None,
            events: None,
            tray_error: None,
            left_open: false,
            paused: false,
            log: vec!["点菜单栏里的 Rune 图标试试：左键一个菜单，右键另一个。".into()],
        }
    }
}

/// 22×22 的模板图标：一条圆环足够看清，模板图只取 alpha
fn tray_icon() -> TrayIcon {
    let size: u32 = 22;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let center = size as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - center;
            let dy = y as f32 + 0.5 - center;
            let r = (dx * dx + dy * dy).sqrt();
            // 半径 6 到 9.5 之间画成实心，中间留空
            let on = (6.0..9.5).contains(&r);
            let i = ((y * size + x) * 4) as usize;
            rgba[i] = 0;
            rgba[i + 1] = 0;
            rgba[i + 2] = 0;
            rgba[i + 3] = if on { 255 } else { 0 };
        }
    }
    TrayIcon::rgba(size, size, rgba).template(true) // macOS 会按明暗自动反色
}

/// 原生菜单（右键）：条目由系统画，勾选状态要应用自己维护
fn native_menu(paused: bool) -> Vec<TrayItem> {
    vec![
        TrayItem::action("show", "Show the demo window"),
        TrayItem::check("pause", "Pause sync", paused),
        TrayItem::Separator,
        TrayItem::action("about", "About Rune tray"),
        TrayItem::action("quit", "Quit demo"),
    ]
}

/// 启动时挂上托盘图标；事件只入队，交给 `poll`
fn setup(a: &mut App, wake: Waker) {
    // 无头截图没有窗口服务器，摸 NSStatusBar 会直接 abort，所以跳过
    if rune::is_headless() {
        return;
    }
    let events: Events = Arc::new(Mutex::new(Vec::new()));
    let inbox = events.clone();
    let spec = TraySpec::new("rune-tray-demo", "Rune", tray_icon())
        .tooltip("Rune tray menu demo")
        .menu(native_menu(false));
    match Tray::new(spec, move |ev| {
        inbox.lock().unwrap().push(ev); // 图标回调很短，只做入队
        wake(); // 叫醒 UI 线程
    }) {
        Ok(tray) => a.tray = Some(tray),
        Err(e) => a.tray_error = Some(e.to_string()),
    }
    a.events = Some(events);
}

/// 每帧开头取事件：左键开应用菜单，右键的选项走这里回来
fn poll(a: &mut App, _: f64, _: &mut Tx) -> bool {
    let Some(events) = &a.events else { return false };
    let batch: Vec<TrayEvent> = std::mem::take(&mut *events.lock().unwrap());
    if batch.is_empty() {
        return false;
    }
    for ev in batch {
        match ev {
            TrayEvent::Activate { .. } => {
                a.left_open = !a.left_open; // 左键：应用自己的菜单
                a.log.push("left click → app menu".into());
            }
            TrayEvent::Menu(id) => {
                match id.as_str() {
                    "pause" => {
                        a.paused = !a.paused;
                        // 勾选状态改了，要把菜单重新交给托盘
                        if let Some(tray) = &a.tray {
                            tray.set_menu(native_menu(a.paused));
                        }
                    }
                    "quit" => std::process::exit(0),
                    _ => {}
                }
                a.log.push(format!("right menu → {id}"));
            }
            _ => {}
        }
    }
    a.log.truncate(8); // 只留最近几条
    true
}

/// 一行日志
fn log_line(k: &Kit, s: &str) -> El {
    text(s.to_owned()).font(k.ty.small).color(k.c.text_muted)
}

fn view(a: &App, cx: &mut Cx<App>) -> El {
    let k = Kit::neutral(cx.system_dark());
    let c = &k.c;

    // 窗口右上角的「托盘占位」：应用菜单挂在它下面，位置和真图标对齐
    let chip = row()
        .key("tray-chip")
        .gap(6.0)
        .padding(8.0)
        .center_y()
        .fill(c.layer_02)
        .radius(k.radius.sm)
        .border(1.0, c.border_muted)
        .child(text("◎".to_owned()).font(k.ty.ui).color(c.text_base))
        .child(text("Rune".to_owned()).font(k.ty.small).color(c.text_base));

    // 菜单是浮层，先攒一个 layer，最后一起挂到根上
    let mut layer: Vec<El> = Vec::new();

    // 应用画的菜单（左键）：条目、快捷键、危险项都由应用决定
    // build 的返回值是「触发元素」：菜单关着时它就是那个 chip，开着时它会成为锚点，
    // 两种情况都必须放进布局里，否则菜单找不到位置
    let tray_chip = Menu::new("left-menu")
        .label("App menu")
        .trigger(chip.clone())
        .open(a.left_open)
        .placement(rune_kit::Placement::BottomEnd) // 菜单右边缘和 chip 对齐
        .item(MenuItem::new("New note").icon(&ic::FILE_DOCUMENT).shortcut("⌘N").on_select(|a: &mut App| {
            a.log.push("left menu → New note".into());
        }))
        .item(MenuItem::new("Preferences…").icon(&ic::SETTINGS_GEAR).shortcut("⌘,").on_select(|a: &mut App| {
            a.log.push("left menu → Preferences".into());
        }))
        .separator()
        .item(MenuItem::new("Quit demo").danger(true).on_select(|a: &mut App| {
            a.log.push("left menu → Quit".into());
        }))
        .on_close(|a: &mut App| a.left_open = false)
        .build(&k, &mut layer);

    let header = row()
        .w_full()
        .gap(12.0)
        .child(col().gap(4.0).child(text("Tray menu demo".to_owned()).font(k.ty.body_medium).color(c.text_base)).child(
            text(match &a.tray_error {
                Some(e) => format!("没有挂上托盘图标：{e}"),
                None => "菜单栏里有一个 Rune 图标：左键应用菜单，右键系统菜单。".to_owned(),
            })
            .font(k.ty.small)
            .color(c.text_muted),
        ))
        .child(rune::el().grow(1.0)) // 把 chip 推到右边
        .child(tray_chip); // 菜单挂在这个元素下面

    // 两张卡片：分别列出两种菜单的内容，方便对照
    let card = |title: &str, rows: Vec<El>| {
        col()
            .grow(1.0)
            .gap(8.0)
            .padding(14.0)
            .fill(c.layer_01)
            .radius(k.radius.md)
            .border(1.0, c.border_muted)
            .child(text(title.to_owned()).font(k.ty.small_medium).color(c.text_muted))
            .children(rows)
    };
    let line = |label: String, hint: &str| row().w_full().child(text(label).font(k.ty.small).color(c.text_base)).child(rune::el().grow(1.0)).child(text(hint.to_owned()).font(k.ty.small).color(c.text_faint));

    let left_card = card(
        "Left click（应用自己画）",
        vec![
            line("New note".into(), "⌘N"),
            line("Preferences…".into(), "⌘,"),
            line("Quit demo".into(), ""),
        ],
    );
    let right_card = card(
        "Right click（系统原生）",
        vec![
            line("Show the demo window".into(), ""),
            line(format!("Pause sync{}", if a.paused { " ✓" } else { "" }), ""),
            line("About Rune tray".into(), ""),
            line("Quit demo".into(), ""),
        ],
    );

    let log_card = col()
        .w_full()
        .gap(6.0)
        .padding(14.0)
        .fill(c.layer_01)
        .radius(k.radius.md)
        .border(1.0, c.border_muted)
        .child(
            row()
                .w_full()
                .child(text("Events".to_owned()).font(k.ty.small_medium).color(c.text_muted))
                .child(rune::el().grow(1.0))
                .child(
                    Button::new("Clear")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|a: &mut App| a.log.clear())
                        .build(&k),
                ),
        )
        .children(a.log.iter().rev().map(|s| log_line(&k, s)));

    let body = col()
        .w_full()
        .h_full()
        .gap(16.0)
        .padding(22.0)
        .child(header)
        .child(row().w_full().gap(16.0).child(left_card).child(right_card))
        .child(log_card);

    // 菜单是浮层，最后叠到最上面
    rune_kit::root(col().w_full().h_full().fill(c.bg_base).child(body), layer)
}

fn main() {
    rune::run(AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        scenes: &[
            ("window", |a: &mut App| a.left_open = false),
            ("left-menu", |a: &mut App| a.left_open = true),
        ],
        ..AppSpec::new("Tray menu", (760.0, 520.0), App::default, view)
    });
}
