//! 系统托盘：`org.kde.StatusNotifierWatcher` + `org.kde.StatusNotifierHost`。
//!
//! Phase 1 只做协议层，不做像素渲染：
//! watcher 拥有总线名并接受注册（标准 service 名和 libappindicator 的 object path
//! 两种形式），注册后从 item 上抓取 Id/Title/Status/IconName/IconPixmap/Menu，
//! 面板拿到的是 `TrayItem` 快照；点击走 `Activate`/`ContextMenu`，dbusmenu 的
//! 菜单内容渲染留到 Phase 2。
//!
//! 我们不向 watcher 发送 `StatusNotifierItemRegistered` 信号：本进程就是唯一的
//! host，注册结果直接进事件通道；少了跨连接发信号的死锁风险。

use std::sync::{Arc, Mutex};

use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::message::{Header, Type};
use zbus::zvariant::OwnedObjectPath;
use zbus::MatchRule;

use crate::error::{Error, Result};

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
const DEFAULT_ITEM_PATH: &str = "/StatusNotifierItem";

/// 托盘图标位图（ARGB32，网络字节序），Panel 用 `GdkMemoryTexture` 直接包装。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconPixmap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// 一个已注册 StatusNotifierItem 的快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayItem {
    /// 注册时使用的总线名（可能是 well-known name）。
    pub service: String,
    pub path: String,
    pub id: String,
    pub title: String,
    /// `Active` / `Passive` / `NeedsAttention`
    pub status: String,
    pub icon_name: String,
    pub icon_pixmap: Option<IconPixmap>,
    /// `Menu` 属性；有值说明菜单要通过 dbusmenu 取。
    pub menu_path: Option<String>,
    pub item_is_menu: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEvent {
    Registered(String),
    Unregistered(String),
    /// 图标/标题/状态有变化（已合并短时间内的多次信号）。
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Registration {
    service: String,
    path: String,
}

/// 把 `RegisterStatusNotifierItem` 的参数解析成 (service, path)。
///
/// 规范允许两种形式：传 object path（服务名取调用方唯一名），
/// 或传总线名（path 固定 `/StatusNotifierItem`）。
fn resolve_registration(arg: &str, sender: &str) -> Registration {
    let arg = arg.trim();
    if arg.starts_with('/') {
        Registration {
            service: sender.to_string(),
            path: arg.to_string(),
        }
    } else if arg.is_empty() {
        Registration {
            service: sender.to_string(),
            path: DEFAULT_ITEM_PATH.to_string(),
        }
    } else {
        Registration {
            service: arg.to_string(),
            path: DEFAULT_ITEM_PATH.to_string(),
        }
    }
}

fn pick_pixmap(pixmaps: Vec<(i32, i32, Vec<u8>)>) -> Option<IconPixmap> {
    pixmaps
        .into_iter()
        .filter(|(width, height, data)| {
            *width > 0 && *height > 0 && data.len() >= (*width as usize * *height as usize * 4)
        })
        .max_by_key(|(width, height, _)| *width as i64 * *height as i64)
        .map(|(width, height, data)| IconPixmap {
            width: width as u32,
            height: height as u32,
            data,
        })
}

struct Shared {
    conn: Connection,
    registrations: Mutex<Vec<Registration>>,
    cache: Mutex<Vec<TrayItem>>,
    events: async_channel::Sender<TrayEvent>,
    refresh_tx: async_channel::Sender<()>,
    refresh_rx: async_channel::Receiver<()>,
}

impl Shared {
    fn request_refresh(&self) {
        let _ = self.refresh_tx.send_blocking(());
    }

    /// 重新抓取所有 item 的属性；失败的 item 保留上一次的快照。
    fn refresh_all(&self) {
        let registrations = self
            .registrations
            .lock()
            .map(|regs| regs.clone())
            .unwrap_or_default();
        let previous = self.cache.lock().map(|c| c.clone()).unwrap_or_default();
        let mut items = Vec::with_capacity(registrations.len());
        for registration in registrations {
            match fetch_item(&self.conn, &registration) {
                Ok(item) => items.push(item),
                Err(err) => {
                    crate::log_warn!("tray: 读取 {} 失败: {err}", registration.service);
                    if let Some(old) = previous
                        .iter()
                        .find(|item| item.service == registration.service)
                    {
                        items.push(old.clone());
                    }
                }
            }
        }
        let changed = match self.cache.lock() {
            Ok(mut cache) => {
                if *cache == items {
                    false
                } else {
                    *cache = items;
                    true
                }
            }
            Err(_) => false,
        };
        if changed {
            let _ = self.events.send_blocking(TrayEvent::Changed);
        }
    }

    fn unregister(&self, service: &str) {
        let removed = match self.registrations.lock() {
            Ok(mut regs) => {
                let before = regs.len();
                regs.retain(|reg| reg.service != service);
                regs.len() != before
            }
            Err(_) => false,
        };
        if removed {
            let _ = self
                .events
                .send_blocking(TrayEvent::Unregistered(service.to_string()));
            self.request_refresh();
        }
    }
}

fn fetch_item(conn: &Connection, registration: &Registration) -> zbus::Result<TrayItem> {
    let proxy = Proxy::new(
        conn,
        registration.service.as_str(),
        registration.path.as_str(),
        ITEM_INTERFACE,
    )?;
    let id: String = proxy.get_property("Id").unwrap_or_default();
    let title: String = proxy.get_property("Title").unwrap_or_default();
    let status: String = proxy.get_property("Status").unwrap_or_default();
    let icon_name: String = proxy.get_property("IconName").unwrap_or_default();
    let menu_path: Option<String> = proxy
        .get_property::<OwnedObjectPath>("Menu")
        .ok()
        .filter(|path| path.as_str() != "/" && !path.as_str().is_empty())
        .map(|path| path.to_string());
    let item_is_menu: bool = proxy.get_property("ItemIsMenu").unwrap_or(false);
    let pixmaps: Vec<(i32, i32, Vec<u8>)> = proxy.get_property("IconPixmap").unwrap_or_default();

    Ok(TrayItem {
        service: registration.service.clone(),
        path: registration.path.clone(),
        id,
        title,
        status,
        icon_name,
        icon_pixmap: pick_pixmap(pixmaps),
        menu_path,
        item_is_menu,
    })
}

struct Watcher {
    shared: Arc<Shared>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: String, #[zbus(header)] header: Header<'_>) {
        let sender = header
            .sender()
            .map(|name| name.to_string())
            .unwrap_or_default();
        let registration = resolve_registration(&service, &sender);
        if registration.service.is_empty() {
            crate::log_warn!("tray: 注册项缺少 service，忽略");
            return;
        }
        let is_new = match self.shared.registrations.lock() {
            Ok(mut regs) => {
                if let Some(existing) = regs
                    .iter_mut()
                    .find(|reg| reg.service == registration.service)
                {
                    existing.path = registration.path.clone();
                    false
                } else {
                    regs.push(registration.clone());
                    true
                }
            }
            Err(_) => return,
        };
        if is_new {
            let _ = self
                .shared
                .events
                .send_blocking(TrayEvent::Registered(registration.service.clone()));
        }
        self.shared.request_refresh();
    }

    fn register_status_notifier_host(&self, service: String) {
        crate::log_info!("tray: 另一个 host 注册了 {}（本进程仍作为 host）", service);
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.shared
            .registrations
            .lock()
            .map(|regs| regs.iter().map(|reg| reg.service.clone()).collect())
            .unwrap_or_default()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
}

struct HostInterface;

#[zbus::interface(name = "org.kde.StatusNotifierHost")]
impl HostInterface {
    #[allow(dead_code)]
    #[zbus(signal)]
    async fn status_notifier_host_registered(
        emitter: &zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::Result<()>;
}

/// SNI 的三种点击语义，独立于 GTK 的鼠标事件。
#[derive(Debug, Clone, Copy)]
pub enum TrayClick {
    Primary,
    Context,
    Secondary,
}

/// 已启动的托盘 host。Drop 时总线名随连接释放。
#[derive(Clone)]
pub struct TrayHost {
    shared: Arc<Shared>,
    events: async_channel::Receiver<TrayEvent>,
}

impl TrayHost {
    /// 连接会话总线、接管 watcher 名并开始监听 item 信号。
    pub fn start() -> Result<Self> {
        let conn = Connection::session()
            .map_err(|err| Error::Unavailable(format!("D-Bus 会话总线不可用: {err}")))?;
        conn.request_name(WATCHER_NAME)
            .map_err(|err| Error::Unavailable(format!("无法取得 {WATCHER_NAME}: {err}")))?;
        let host_name = format!("org.kde.StatusNotifierHost-{}", std::process::id());
        if let Err(err) = conn.request_name(host_name.as_str()) {
            crate::log_warn!("tray: 无法取得 {host_name}: {err}");
        }

        let (events_tx, events_rx) = async_channel::unbounded();
        let (refresh_tx, refresh_rx) = async_channel::unbounded();
        let shared = Arc::new(Shared {
            conn,
            registrations: Mutex::new(Vec::new()),
            cache: Mutex::new(Vec::new()),
            events: events_tx,
            refresh_tx,
            refresh_rx,
        });

        shared
            .conn
            .object_server()
            .at(
                WATCHER_PATH,
                Watcher {
                    shared: shared.clone(),
                },
            )
            .map_err(|err| Error::Other(format!("挂载 StatusNotifierWatcher 失败: {err}")))?;
        let _ = shared
            .conn
            .object_server()
            .at(WATCHER_PATH.replace("Watcher", "Host"), HostInterface);

        // 告诉已经在跑的应用：host 起来了。libayatana 等实现靠这个信号
        // 在 Shell 重启后重新注册；不发的话托盘会一直空到应用自己重启。
        if let Err(err) = shared.conn.emit_signal(
            None::<&str>,
            WATCHER_PATH,
            WATCHER_NAME,
            "StatusNotifierHostRegistered",
            &(),
        ) {
            crate::log_warn!("tray: 发送 HostRegistered 失败: {err}");
        }

        spawn_refresh_worker(shared.clone());
        spawn_item_monitor(shared.clone());
        spawn_name_monitor(shared.clone());

        Ok(Self {
            shared,
            events: events_rx,
        })
    }

    pub fn events(&self) -> async_channel::Receiver<TrayEvent> {
        self.events.clone()
    }

    /// 当前 item 快照（不触发 D-Bus 调用）。
    pub fn items(&self) -> Vec<TrayItem> {
        self.shared
            .cache
            .lock()
            .map(|cache| cache.clone())
            .unwrap_or_default()
    }

    /// 返回 Some(path) 时由 UI 渲染 dbusmenu；None 表示已交给应用。
    /// Menu 属性的存在不代表左键应打开菜单，必须尊重 ItemIsMenu。
    pub fn click(
        &self,
        item: &TrayItem,
        click: TrayClick,
        x: i32,
        y: i32,
    ) -> Result<Option<String>> {
        match click {
            TrayClick::Primary if !item.item_is_menu => {
                match self.activate(&item.service, x, y) {
                    Ok(()) => Ok(None),
                    // 部分 AppIndicator 没有实现 Activate，保留菜单作为入口。
                    Err(err) => match &item.menu_path {
                        Some(path) => {
                            crate::log_warn!("tray: Activate 失败，回退菜单: {err}");
                            Ok(Some(path.clone()))
                        }
                        None => Err(err),
                    },
                }
            }
            TrayClick::Primary | TrayClick::Context => match &item.menu_path {
                Some(path) => Ok(Some(path.clone())),
                None => self.context_menu(&item.service, x, y).map(|()| None),
            },
            TrayClick::Secondary => self.secondary_activate(&item.service, x, y).map(|()| None),
        }
    }

    pub fn activate(&self, service: &str, x: i32, y: i32) -> Result<()> {
        self.call(service, "Activate", (x, y))
    }

    pub fn secondary_activate(&self, service: &str, x: i32, y: i32) -> Result<()> {
        self.call(service, "SecondaryActivate", (x, y))
    }

    pub fn context_menu(&self, service: &str, x: i32, y: i32) -> Result<()> {
        self.call(service, "ContextMenu", (x, y))
    }

    pub fn scroll(&self, service: &str, delta: i32, orientation: &str) -> Result<()> {
        self.call(service, "Scroll", (delta, orientation.to_string()))
    }

    fn proxy(&self, service: &str) -> Result<Proxy<'static>> {
        let path = self
            .shared
            .registrations
            .lock()
            .ok()
            .and_then(|regs| {
                regs.iter()
                    .find(|reg| reg.service == service)
                    .map(|reg| reg.path.clone())
            })
            .ok_or_else(|| Error::Other(format!("托盘项 {service} 未注册")))?;
        Proxy::new_owned(
            self.shared.conn.clone(),
            service.to_string(),
            path,
            ITEM_INTERFACE.to_string(),
        )
        .map_err(|err| Error::Other(format!("托盘项 {service} 不可用: {err}")))
    }

    fn call<B: serde::Serialize + zbus::zvariant::Type>(
        &self,
        service: &str,
        method: &str,
        body: B,
    ) -> Result<()> {
        let proxy = self.proxy(service)?;
        proxy
            .call_method(method, &body)
            .map(|_| ())
            .map_err(|err| Error::Other(format!("调用 {service}.{method} 失败: {err}")))
    }
}

fn spawn_refresh_worker(shared: Arc<Shared>) {
    std::thread::spawn(move || {
        while shared.refresh_rx.recv_blocking().is_ok() {
            // 启动时每个 item 都会连发 NewIcon/NewTitle，合并成一次刷新。
            while shared.refresh_rx.try_recv().is_ok() {}
            std::thread::sleep(std::time::Duration::from_millis(120));
            while shared.refresh_rx.try_recv().is_ok() {}
            shared.refresh_all();
        }
    });
}

fn spawn_item_monitor(shared: Arc<Shared>) {
    std::thread::spawn(move || {
        let rule = match MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(ITEM_INTERFACE)
            .map(|builder| builder.build())
        {
            Ok(rule) => rule,
            Err(err) => {
                crate::log_warn!("tray: 无法构造 match rule: {err}");
                return;
            }
        };
        match MessageIterator::for_match_rule(rule, &shared.conn, Some(64)) {
            Ok(iterator) => {
                for message in iterator {
                    if message.is_ok() {
                        shared.request_refresh();
                    }
                }
                crate::log_warn!("tray: item 信号流结束");
            }
            Err(err) => crate::log_warn!("tray: 订阅 item 信号失败: {err}"),
        }
    });
}

fn spawn_name_monitor(shared: Arc<Shared>) {
    std::thread::spawn(move || {
        let rule = match (|| {
            let builder = MatchRule::builder()
                .msg_type(Type::Signal)
                .sender("org.freedesktop.DBus")?
                .interface("org.freedesktop.DBus")?
                .member("NameOwnerChanged")?;
            Ok::<_, zbus::Error>(builder.build())
        })() {
            Ok(rule) => rule,
            Err(err) => {
                crate::log_warn!("tray: 无法构造 NameOwnerChanged rule: {err}");
                return;
            }
        };
        match MessageIterator::for_match_rule(rule, &shared.conn, Some(64)) {
            Ok(iterator) => {
                for message in iterator {
                    let Ok(message) = message else { continue };
                    let Ok(body) = message.body().deserialize::<(String, String, String)>() else {
                        continue;
                    };
                    let (name, _old_owner, new_owner) = body;
                    if !name.is_empty() && new_owner.is_empty() {
                        shared.unregister(&name);
                    }
                }
            }
            Err(err) => crate::log_warn!("tray: 订阅 NameOwnerChanged 失败: {err}"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct Probe {
        calls: Arc<Mutex<Vec<(String, i32, i32)>>>,
        fail_activate: Arc<std::sync::atomic::AtomicBool>,
    }

    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl Probe {
        fn activate(&self, x: i32, y: i32) -> zbus::fdo::Result<()> {
            self.calls.lock().unwrap().push(("activate".into(), x, y));
            if self
                .fail_activate
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                return Err(zbus::fdo::Error::UnknownMethod(
                    "Activate unavailable".into(),
                ));
            }
            Ok(())
        }
        fn context_menu(&self, x: i32, y: i32) {
            self.calls.lock().unwrap().push(("context".into(), x, y));
        }
        fn secondary_activate(&self, x: i32, y: i32) {
            self.calls.lock().unwrap().push(("secondary".into(), x, y));
        }
        #[zbus(property)]
        fn menu(&self) -> OwnedObjectPath {
            OwnedObjectPath::try_from("/Menu").unwrap()
        }
        #[zbus(property)]
        fn item_is_menu(&self) -> bool {
            false
        }
    }

    /// 必须在 dbus-run-session 下显式执行，不能接管用户的真实 watcher。
    #[test]
    #[ignore = "requires an isolated session bus (dbus-run-session)"]
    fn tray_click_protocol() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let fail_activate = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let conn = zbus::blocking::connection::Builder::session()
            .unwrap()
            .name("dev.yimi.TrayProbe")
            .unwrap()
            .serve_at(
                "/Probe",
                Probe {
                    calls: calls.clone(),
                    fail_activate: fail_activate.clone(),
                },
            )
            .unwrap()
            .build()
            .unwrap();
        let host = TrayHost::start().unwrap();
        // 使用 AppIndicator 的自定义 object path 注册，验证调用没有发往默认路径。
        let watcher = Proxy::new(&conn, WATCHER_NAME, WATCHER_PATH, WATCHER_NAME).unwrap();
        watcher
            .call_method("RegisterStatusNotifierItem", &("/Probe",))
            .unwrap();
        host.shared.refresh_all();
        let mut item = host.items().into_iter().next().unwrap();
        assert_eq!(item.menu_path.as_deref(), Some("/Menu"));
        assert!(!item.item_is_menu);
        assert_eq!(host.click(&item, TrayClick::Primary, 31, 17).unwrap(), None);
        assert_eq!(*calls.lock().unwrap(), vec![("activate".into(), 31, 17)]);
        assert_eq!(
            host.click(&item, TrayClick::Context, 32, 18).unwrap(),
            Some("/Menu".into())
        );
        assert_eq!(calls.lock().unwrap().len(), 1); // 菜单由 Shell 渲染，不调用 Activate。
        item.item_is_menu = true;
        assert_eq!(
            host.click(&item, TrayClick::Primary, 33, 19).unwrap(),
            Some("/Menu".into())
        );
        assert_eq!(calls.lock().unwrap().len(), 1);
        item.item_is_menu = false;
        fail_activate.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(
            host.click(&item, TrayClick::Primary, 34, 20).unwrap(),
            Some("/Menu".into())
        );
        item.menu_path = None;
        assert!(host.click(&item, TrayClick::Primary, 35, 21).is_err());
        host.click(&item, TrayClick::Context, 36, 22).unwrap();
        host.click(&item, TrayClick::Secondary, 37, 23).unwrap();
        let calls = calls.lock().unwrap();
        assert_eq!(calls[3], ("context".into(), 36, 22));
        assert_eq!(calls[4], ("secondary".into(), 37, 23));
    }

    #[test]
    fn object_path_registration_uses_sender() {
        let reg = resolve_registration("/org/ayatana/NotificationItem/app", ":1.42");
        assert_eq!(reg.service, ":1.42");
        assert_eq!(reg.path, "/org/ayatana/NotificationItem/app");
    }

    #[test]
    fn bus_name_registration_uses_default_path() {
        let reg = resolve_registration("org.kde.StatusNotifierItem-1234-1", ":1.42");
        assert_eq!(reg.service, "org.kde.StatusNotifierItem-1234-1");
        assert_eq!(reg.path, DEFAULT_ITEM_PATH);
    }

    #[test]
    fn empty_argument_falls_back_to_sender() {
        let reg = resolve_registration("  ", ":1.7");
        assert_eq!(reg.service, ":1.7");
        assert_eq!(reg.path, DEFAULT_ITEM_PATH);
    }

    #[test]
    fn pixmap_picks_largest() {
        let small = (8, 8, vec![0u8; 8 * 8 * 4]);
        let large = (22, 22, vec![1u8; 22 * 22 * 4]);
        let picked = pick_pixmap(vec![small, large]).unwrap();
        assert_eq!((picked.width, picked.height), (22, 22));
    }

    #[test]
    fn pixmap_rejects_short_buffers() {
        assert!(pick_pixmap(vec![(16, 16, vec![0u8; 10])]).is_none());
    }
}
