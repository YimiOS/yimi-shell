//! 真实 niri 会话里的截图测试。
//!
//! 默认忽略（CI/无显示环境不应抓屏）；在 Yimi 会话里手工跑：
//!
//! ```text
//! cargo test -p yimi-capture --test niri_real -- --ignored
//! ```

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use yimi_capture::{CaptureBackend, CaptureMode, CaptureRequest, NiriCapture};

fn temp_png() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    // 不能用 /tmp：DSH 沙箱里的 /tmp 与 niri 进程看到的不是同一个目录。
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("real-capture-{}-{stamp}.png", std::process::id()))
}

#[test]
#[ignore = "需要真实 niri 会话（会抓屏）"]
fn screen_capture_writes_a_png() {
    let path = temp_png();
    let request = CaptureRequest::new(CaptureMode::Screen, &path).unwrap();
    let backend = NiriCapture::new();
    backend.capture(&request).expect("截屏失败");

    let bytes = std::fs::read(&path).expect("截图文件不存在");
    assert!(bytes.len() > 8);
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let _ = std::fs::remove_file(&path);
}
