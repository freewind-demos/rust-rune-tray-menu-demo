# rust-rune-tray-menu-demo

![Window](shots/window.png)

## 简介

托盘图标 + 两套菜单：**左键弹应用自己画的菜单，右键弹系统原生菜单**。

菜单栏里放一个 Rune 图标（`NSStatusItem` / StatusNotifierItem / `Shell_NotifyIcon`，三个平台都由 Rune 的 `Tray` 封装）。点它的时候，两种点击走两条完全不同的路：

- **左键**：系统只把一个「图标被点了」的事件交给应用（`TrayEvent::Activate`），菜单、位置、条目全由应用自己决定。这里用 `rune-kit` 的 `Menu` 挂在窗口右上角的托盘占位上，条目带图标和快捷键。
- **右键**：由系统直接弹 Rune 交给托盘的原生菜单（`TraySpec::menu`），条目是系统画的，勾选状态也跟着系统走。点哪一条会以 `TrayEvent::Menu(id)` 回到应用。

两张菜单内容故意做得不一样：左边是 New note / Preferences / Quit，右边是 Show the demo window / Pause sync / About / Quit。点过之后窗口下方的 Events 会记下是哪一边来的。

![Left menu](shots/left-menu.png)

## 快速开始

### 环境要求

- Rust 1.85+（Rune 的依赖用到了 2024 edition）
- macOS / Windows / Linux，能访问 GitHub（首次编译要拉 Rune 的源码）
- Linux 需要一个托盘宿主（KDE、waybar 等；GNOME 要装扩展），否则图标会等宿主出现后才显示

### 运行

```bash
cargo run
```

窗口打开后看**菜单栏右侧**，会多出一个圆环图标，tooltip 是 `Rune tray menu demo`。左键点它，窗口里会弹出应用菜单；右键点它，菜单栏下面会弹出系统菜单。

无头截图（不开窗口，也不挂托盘）：

```bash
cargo run -- --snap window.png --scale 2 --size 760x520
cargo run -- --snap left-menu.png --scene left-menu --scale 2 --size 760x520
```

`shots/` 里就是这两张，2 倍图。

## 注意事项

**左键和右键不可能拿到同一份「菜单」。** macOS 的 `NSStatusItem` 在右键时由 AppKit 自己弹出菜单，不把这次点击交给应用；Rune 只把**左键**作为 `TrayEvent::Activate` 递过来。所以想让两边不一样，唯一可行的分工就是：右键用原生菜单（应用提供条目），左键由应用画一个自己的菜单。这不是偷懒，是平台边界。

**`Tray` 必须存在应用状态里。** `Tray` 一被 drop，图标立刻从菜单栏消失。写成 `Tray::new(...).ok()` 丢掉返回值，会看到图标闪一下就没了。

**`Tray::new` 要在主线程。** macOS 上是硬性要求，所以放在 `AppSpec::setup`（主线程跑一次）里，而不是随便一个回调里。事件回调运行在托盘自己的线程：不要在里面改应用状态，塞进 `Arc<Mutex<Vec<_>>>`，再 `waker()` 叫醒 UI 线程。

**无头截图要跳过托盘。** 没有窗口服务器时创建 `NSStatusItem` 会直接 `abort`（不是返回 `Err`），所以 `setup` 开头先 `if rune::is_headless() { return; }`。窗口照样能在无头下画出来。

**勾选状态要自己回写。** 原生菜单是「快照」，`Pause sync` 被点后应用把 `paused` 翻了，必须再 `tray.set_menu(native_menu(paused))`，菜单上的勾才会跟着变；只改应用状态，菜单还是旧的。

**模板图标只认 alpha。** macOS 上 `TrayIcon::rgba(..).template(true)` 用 alpha 当遮罩，RGB 填什么都无所谓，系统会按菜单栏明暗自动反色。所以这里画了一个 22×22 的圆环，RGB 全 0、环上 alpha 255。

## 教程

### 1. 挂上托盘

```rust
let spec = TraySpec::new("rune-tray-demo", "Rune", tray_icon())
    .tooltip("Rune tray menu demo")
    .menu(native_menu(false)); // 右键用的原生菜单
let tray = Tray::new(spec, move |ev| {
    inbox.lock().unwrap().push(ev); // 只入队
    wake();                          // 叫醒 UI 线程
})?;
```

`TraySpec::new(id, title, icon)` 里 `title` 在 Linux 上是无障碍名称、在 macOS 上不显示；真正显示的是图标和 tooltip。

### 2. 事件走队列，`poll` 里处理

托盘回调在别的线程，不能直接 `&mut App`。用一个信箱 + `Waker`：

```rust
fn poll(a: &mut App, _: f64, _: &mut Tx) -> bool {
    let batch: Vec<TrayEvent> = std::mem::take(&mut *events.lock().unwrap());
    for ev in batch {
        match ev {
            TrayEvent::Activate { .. } => a.left_open = !a.left_open,
            TrayEvent::Menu(id) => { /* 处理原生菜单的选项 */ }
            _ => {}
        }
    }
    !batch.is_empty()
}
```

返回 `true` 表示这一帧状态变了，Rune 会重画。

### 3. 左键：应用自己的 `Menu`

```rust
let tray_chip = Menu::new("left-menu")
    .trigger(chip)                       // 挂在托盘占位下面
    .open(a.left_open)                   // 开关由应用状态决定
    .item(MenuItem::new("New note").icon(&ic::FILE_DOCUMENT).shortcut("⌘N")
        .on_select(|a: &mut App| a.log.push("left menu → New note".into())))
    .separator()
    .item(MenuItem::new("Quit demo").danger(true))
    .on_close(|a: &mut App| a.left_open = false)
    .build(&k, &mut layer);
```

**`build` 的返回值必须放回布局。** 它是「触发元素」：关着时就是那个 chip，开着时它变成菜单的锚点。丢掉返回值，菜单没有锚点，点了也不会出现。

### 4. 右键：原生菜单 + 回写勾选

```rust
fn native_menu(paused: bool) -> Vec<TrayItem> {
    vec![
        TrayItem::action("show", "Show the demo window"),
        TrayItem::check("pause", "Pause sync", paused),
        TrayItem::Separator,
        TrayItem::action("about", "About Rune tray"),
        TrayItem::action("quit", "Quit demo"),
    ]
}
```

`TrayItem::check` 的勾是系统画的，应用只在选中后改自己的布尔值并 `set_menu` 一次。

### 5. 无头截图

```bash
cargo run -- --snap shots/left-menu.png --scene left-menu --scale 2 --size 760x520 --at 1.0
```

场景只把 `left_open` 置为 `true`，让应用菜单在截图里展开；无头下没有真托盘，但这不影响菜单本身的渲染。
