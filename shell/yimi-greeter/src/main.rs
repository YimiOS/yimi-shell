mod users;
// greetd owns authentication and session creation; only the Yimi session is offered.
use gtk::{gio, glib, prelude::*};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    io::{Read, Write},
    os::unix::net::UnixStream,
    rc::Rc,
    sync::mpsc,
    time::Duration,
};

const SESSION: &str = "/usr/local/bin/yimi-compositor-session";
const MAX_FRAME: usize = 1024 * 1024;

fn exchange(stream: &mut UnixStream, request: Value) -> Result<Value, String> {
    let bytes = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    stream
        .write_all(&(bytes.len() as u32).to_le_bytes())
        .map_err(|e| e.to_string())?;
    stream.write_all(&bytes).map_err(|e| e.to_string())?;
    let mut header = [0; 4];
    stream.read_exact(&mut header).map_err(|e| e.to_string())?;
    let len = u32::from_le_bytes(header) as usize;
    if len > MAX_FRAME {
        return Err("认证响应过大".into());
    }
    let mut body = vec![0; len];
    stream.read_exact(&mut body).map_err(|e| e.to_string())?;
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

fn main() -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id("dev.yimi.Greeter")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(build);
    app.run()
}

fn build(app: &gtk::Application) {
    let preview = std::env::var_os("YIMI_GREETER_PREVIEW").is_some();
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Yimi 登录")
        .default_width(960)
        .default_height(640)
        .decorated(preview)
        .build();
    if !preview {
        window.fullscreen();
    }
    window.add_css_class("greeter");
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gtk::prelude::WidgetExt::display(&window),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    header.add_css_class("header");
    page.append(&header);
    let clock = gtk::Label::new(None);
    clock.add_css_class("clock");
    let date = gtk::Label::new(None);
    date.add_css_class("date");
    let update_time = {
        let clock = clock.clone();
        let date = date.clone();
        move || {
            if let Ok(now) = glib::DateTime::now_local() {
                if let Ok(text) = now.format("%H:%M") {
                    clock.set_text(&text);
                }
                if let Ok(text) = now.format("%m月%d日  %A") {
                    date.set_text(&text);
                }
            }
        }
    };
    update_time();
    glib::timeout_add_local(Duration::from_secs(15), move || {
        update_time();
        glib::ControlFlow::Continue
    });
    page.append(&clock);
    page.append(&date);
    let center = gtk::Box::new(gtk::Orientation::Vertical, 0);
    center.set_vexpand(true);
    center.set_valign(gtk::Align::Center);
    center.set_halign(gtk::Align::Center);
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 14);
    outer.set_width_request(300);
    outer.set_halign(gtk::Align::Center);
    let avatar = gtk::Label::new(Some("Y"));
    avatar.add_css_class("avatar");
    avatar.set_halign(gtk::Align::Center);
    let selected_name = gtk::Label::new(Some("欢迎使用 Yimi"));
    selected_name.add_css_class("account-name");
    let username = gtk::Entry::builder().placeholder_text("用户名").build();
    username.set_tooltip_text(Some("登录用户名"));
    let answer = gtk::PasswordEntry::builder().show_peek_icon(true).build();
    answer.set_tooltip_text(Some("认证密码"));
    answer.set_visible(false);
    let message = gtk::Label::new(Some("正在查找本机用户…"));
    message.add_css_class("status");
    message.set_wrap(true);
    message.set_max_width_chars(32);
    let submit = gtk::Button::with_label("登录 Yimi  →");
    submit.add_css_class("primary");
    let reset = gtk::Button::with_label("取消登录");
    reset.add_css_class("text-button");
    reset.set_sensitive(false);
    for child in [
        avatar.upcast_ref::<gtk::Widget>(),
        selected_name.upcast_ref(),
        username.upcast_ref(),
        answer.upcast_ref(),
        message.upcast_ref(),
        submit.upcast_ref(),
        reset.upcast_ref(),
    ] {
        outer.append(child);
    }
    center.append(&outer);
    page.append(&center);
    let accounts = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    accounts.set_halign(gtk::Align::Center);
    accounts.add_css_class("accounts");
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&accounts)
        .build();
    scroller.set_min_content_height(100);
    page.append(&scroller);
    let footer = gtk::Label::new(Some(if preview {
        "界面预览 · 选择账户查看登录界面"
    } else {
        "选择账户以登录 Yimi 桌面"
    }));
    footer.add_css_class("footer");
    page.append(&footer);
    window.set_child(Some(&page));

    // The dedicated worker owns the socket. PAM exchanges never block the GTK thread.
    let (requests, incoming) = mpsc::channel::<Value>();
    let (outgoing, responses) = mpsc::channel::<Result<Value, String>>();
    if !preview {
        std::thread::spawn(move || {
            let result = std::env::var_os("GREETD_SOCK")
                .ok_or_else(|| "未设置 GREETD_SOCK".to_string())
                .and_then(|p| UnixStream::connect(p).map_err(|e| e.to_string()));
            match result {
                Ok(mut stream) => {
                    for request in incoming {
                        let response = exchange(&mut stream, request);
                        let failed = response.is_err();
                        if outgoing.send(response).is_err() || failed {
                            break;
                        }
                    }
                }
                Err(e) => {
                    let _ = outgoing.send(Err(e));
                }
            }
        });
    }
    let state = Rc::new(Cell::new(0u8)); // 0 username, 1 PAM response, 2 starting, 3 cancelling
    let busy = Rc::new(Cell::new(false));
    let pending_message = Rc::new(RefCell::new(String::new()));
    let (user_tx, user_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = user_tx.send(users::discover());
    });
    {
        let (username, selected_name, avatar, state, busy, message) = (
            username.clone(),
            selected_name.clone(),
            avatar.clone(),
            state.clone(),
            busy.clone(),
            message.clone(),
        );
        glib::timeout_add_local(Duration::from_millis(80), move || {
            let Ok(users) = user_rx.try_recv() else {
                return glib::ControlFlow::Continue;
            };
            if let Some(first) = users.first() {
                username.set_text(&first.login);
                username.set_visible(false);
                selected_name.set_text(&first.name);
                avatar.set_text(&first.initial());
                message.set_text("欢迎回来");
            } else {
                message.set_text("请输入登录用户名");
            }
            for user in users {
                let content = gtk::Box::new(gtk::Orientation::Vertical, 5);
                let icon = gtk::Label::new(Some(&user.initial()));
                icon.add_css_class("account-avatar");
                icon.set_halign(gtk::Align::Center);
                icon.set_valign(gtk::Align::Center);
                content.append(&icon);
                content.append(&gtk::Label::new(Some(&user.name)));
                let button = gtk::Button::builder()
                    .child(&content)
                    .tooltip_text(&user.login)
                    .build();
                button.add_css_class("account-button");
                let (username, selected_name, avatar, state, busy, message) = (
                    username.clone(),
                    selected_name.clone(),
                    avatar.clone(),
                    state.clone(),
                    busy.clone(),
                    message.clone(),
                );
                button.connect_clicked(move |_| {
                    if state.get() != 0 || busy.get() {
                        return;
                    }
                    username.set_text(&user.login);
                    username.set_visible(false);
                    selected_name.set_text(&user.name);
                    avatar.set_text(&user.initial());
                    message.set_text("欢迎回来");
                });
                accounts.append(&button);
            }
            let other = gtk::Button::with_label("其他用户");
            other.add_css_class("text-button");
            let (username, selected_name, avatar, state, busy, message) = (
                username.clone(),
                selected_name.clone(),
                avatar.clone(),
                state.clone(),
                busy.clone(),
                message.clone(),
            );
            other.connect_clicked(move |_| {
                if state.get() != 0 || busy.get() {
                    return;
                }
                username.set_text("");
                username.set_visible(true);
                username.grab_focus();
                selected_name.set_text("其他用户");
                avatar.set_text("＋");
                message.set_text("请输入登录用户名");
            });
            accounts.append(&other);
            glib::ControlFlow::Break
        });
    }

    {
        let (state, busy, requests, username, answer, message) = (
            state.clone(),
            busy.clone(),
            requests.clone(),
            username.clone(),
            answer.clone(),
            message.clone(),
        );
        submit.connect_clicked(move |_| {
            if busy.get() || preview {
                return;
            }
            let request = if state.get() == 0 {
                let name = username.text().trim().to_owned();
                if name.is_empty() {
                    message.set_text("请输入用户名");
                    return;
                }
                json!({"type":"create_session", "username":name})
            } else {
                let response = answer.text().to_string();
                answer.set_text("");
                json!({"type":"post_auth_message_response", "response":response})
            };
            busy.set(true);
            if requests.send(request).is_err() {
                message.set_text("认证连接已关闭，请重启登录界面");
            }
        });
    }
    {
        let username_submit = submit.clone();
        username.connect_activate(move |_| {
            username_submit.emit_clicked();
        });
        let submit = submit.clone();
        answer.connect_activate(move |_| {
            submit.emit_clicked();
        });
    }
    {
        let (state, busy, requests, answer) = (
            state.clone(),
            busy.clone(),
            requests.clone(),
            answer.clone(),
        );
        reset.connect_clicked(move |_| {
            if busy.get() {
                return;
            }
            answer.set_text("");
            state.set(3);
            busy.set(true);
            let _ = requests.send(json!({"type":"cancel_session"}));
        });
    }
    let app = app.clone();
    glib::timeout_add_local(Duration::from_millis(30), move || {
        if let Ok(result) = responses.try_recv() {
            busy.set(false);
            match result {
                Err(_) => {
                    message.set_text("认证连接失败，请检查 greetd 服务后重启登录界面");
                    submit.set_sensitive(false);
                    reset.set_sensitive(false);
                    return glib::ControlFlow::Break;
                }
                Ok(response) => {
                    match response["type"].as_str().unwrap_or("") {
                        "auth_message" => {
                            state.set(1);
                            let text = response["auth_message"].as_str().unwrap_or("认证");
                            match response["auth_message_type"].as_str().unwrap_or("") {
                                "secret" | "visible" => {
                                    message.set_text(text);
                                    answer.set_visible(true);
                                    // PasswordEntry intentionally masks even PAM's visible prompts.
                                    answer.grab_focus();
                                }
                                "info" | "error" => {
                                    *pending_message.borrow_mut() = text.to_owned();
                                    message.set_text(text);
                                    busy.set(true);
                                    let _ = requests.send(json!({"type":"post_auth_message_response", "response":null}));
                                }
                                _ => {
                                    message.set_text("不支持的认证提示");
                                }
                            }
                        }
                        "success" if state.get() == 3 => {
                            state.set(0);
                            answer.set_visible(false);
                            message.set_text(if pending_message.borrow().is_empty() {
                                "请输入用户名"
                            } else {
                                "登录失败，请重新输入用户名"
                            });
                            pending_message.borrow_mut().clear();
                            username.grab_focus();
                        }
                        "success" if state.get() == 2 => {
                            app.quit();
                            return glib::ControlFlow::Break;
                        }
                        "success" => {
                            state.set(2);
                            busy.set(true);
                            answer.set_text("");
                            message.set_text("正在启动 Yimi 桌面…");
                            let _ = requests.send(json!({"type":"start_session", "cmd":[SESSION], "env":["XDG_CURRENT_DESKTOP=Yimi", "XDG_SESSION_DESKTOP=Yimi", "XDG_SESSION_TYPE=wayland"]}));
                        }
                        "error" => {
                            answer.set_text("");
                            *pending_message.borrow_mut() = "登录失败".into();
                            message.set_text("登录失败，请重新登录");
                            state.set(3);
                            busy.set(true);
                            let _ = requests.send(json!({"type":"cancel_session"}));
                        }
                        _ => {
                            message.set_text("认证服务返回未知响应");
                        }
                    }
                }
            }
        }
        submit.set_sensitive(!preview && !busy.get() && state.get() < 2);
        reset.set_sensitive(!preview && !busy.get() && state.get() != 0);
        username.set_sensitive(!busy.get() && state.get() == 0);
        answer.set_sensitive(!busy.get() && state.get() == 1);
        glib::ControlFlow::Continue
    });
    window.present();
    if preview {
        if let Some(path) = std::env::var_os("YIMI_GREETER_SCREENSHOT") {
            let capture_window = window.clone();
            glib::timeout_add_local_once(Duration::from_millis(800), move || {
                let paintable = gtk::WidgetPaintable::new(Some(&capture_window));
                let snapshot = gtk::Snapshot::new();
                paintable.snapshot(
                    &snapshot,
                    capture_window.width() as f64,
                    capture_window.height() as f64,
                );
                if let (Some(node), Some(renderer)) =
                    (snapshot.to_node(), capture_window.renderer())
                {
                    let texture = renderer.render_texture(&node, None);
                    if let Err(error) = texture.save_to_png(std::path::Path::new(&path)) {
                        eprintln!("preview screenshot: {error}");
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn framed_exchange_and_fixed_session() {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        let worker = std::thread::spawn(move || {
            let mut header = [0; 4];
            server.read_exact(&mut header).unwrap();
            let mut body = vec![0; u32::from_le_bytes(header) as usize];
            server.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["cmd"], json!([SESSION]));
            let reply = br#"{"type":"success"}"#;
            server
                .write_all(&(reply.len() as u32).to_le_bytes())
                .unwrap();
            for byte in reply {
                server.write_all(&[*byte]).unwrap();
            }
        });
        assert_eq!(
            exchange(
                &mut client,
                json!({"type":"start_session", "cmd":[SESSION]})
            )
            .unwrap()["type"],
            "success"
        );
        worker.join().unwrap();
    }
    #[test]
    fn rejects_oversized_frame() {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        let worker = std::thread::spawn(move || {
            let mut header = [0; 4];
            server.read_exact(&mut header).unwrap();
            let mut body = vec![0; u32::from_le_bytes(header) as usize];
            server.read_exact(&mut body).unwrap();
            server
                .write_all(&((MAX_FRAME + 1) as u32).to_le_bytes())
                .unwrap();
        });
        assert!(exchange(&mut client, json!({"type":"cancel_session"})).is_err());
        worker.join().unwrap();
    }
}
