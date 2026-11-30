//! niri 后端：niri IPC 的截图与取色。

use std::path::PathBuf;

use crate::{
    run, timeout_for, validate_request, wait_for_file, CaptureBackend, CaptureMode, CaptureRequest,
    Color, Error, Result,
};

/// `niri msg` 适配。
#[derive(Debug, Clone)]
pub struct NiriCapture {
    program: String,
}

impl Default for NiriCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl NiriCapture {
    pub fn new() -> Self {
        Self {
            program: "niri".to_string(),
        }
    }

    /// 测试或自定义安装路径用。
    pub fn with_program(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
        }
    }

    fn arguments(&self, request: &CaptureRequest) -> Vec<String> {
        let pointer = if request.show_pointer {
            "true"
        } else {
            "false"
        };
        let path = request.path.to_string_lossy().into_owned();
        match request.mode {
            CaptureMode::Screen => vec![
                "msg".into(),
                "action".into(),
                "screenshot-screen".into(),
                "--show-pointer".into(),
                pointer.into(),
                "--path".into(),
                path,
            ],
            CaptureMode::Window { id } => {
                let mut args = vec!["msg".into(), "action".into(), "screenshot-window".into()];
                if let Some(id) = id {
                    args.push("--id".into());
                    args.push(id.to_string());
                }
                args.push("--show-pointer".into());
                args.push(pointer.into());
                args.push("--path".into());
                args.push(path);
                args
            }
            CaptureMode::Region => vec![
                "msg".into(),
                "action".into(),
                "screenshot".into(),
                "--show-pointer".into(),
                pointer.into(),
                "--path".into(),
                path,
            ],
        }
    }
}

impl CaptureBackend for NiriCapture {
    fn name(&self) -> &'static str {
        "niri"
    }

    fn capture(&self, request: &CaptureRequest) -> Result<PathBuf> {
        validate_request(request)?;
        let output = run(&self.program, &self.arguments(request))?;
        // niri 成功时没有 stdout；stderr 可能有警告，但不影响文件。
        let _ = output;
        wait_for_file(&request.path, timeout_for(request.mode))?;
        Ok(request.path.clone())
    }

    fn pick_color(&self) -> Result<Color> {
        let output = run(
            &self.program,
            &["msg".into(), "--json".into(), "pick-color".into()],
        )?;
        parse_picked_color(&output.stdout)
    }
}

/// 解析 `niri msg --json pick-color` 的输出。
///
/// 格式是 `{"rgb":[0.1,0.2,0.3]}`；用户取消时是 `null`。
pub(crate) fn parse_picked_color(stdout: &[u8]) -> Result<Color> {
    let value: serde_json::Value = serde_json::from_slice(stdout)
        .map_err(|error| Error::Parse(format!("pick-color JSON：{error}")))?;
    if value.is_null() {
        return Err(Error::NoColor);
    }
    let channels = value
        .get("rgb")
        .and_then(|rgb| rgb.as_array())
        .ok_or_else(|| Error::Parse("pick-color 缺少 rgb 数组".to_string()))?;
    if channels.len() != 3 {
        return Err(Error::Parse("pick-color rgb 长度不是 3".to_string()));
    }
    let mut out = [0u8; 3];
    for (index, channel) in channels.iter().enumerate() {
        let value = channel
            .as_f64()
            .ok_or_else(|| Error::Parse("pick-color 通道不是数字".to_string()))?;
        out[index] = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    Ok(Color::new(out[0], out[1], out[2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_arguments_include_pointer_and_path() {
        let backend = NiriCapture::new();
        let request = CaptureRequest::new(CaptureMode::Screen, "/tmp/shot.png")
            .unwrap()
            .show_pointer(true);
        let args = backend.arguments(&request);
        assert_eq!(
            args,
            vec![
                "msg",
                "action",
                "screenshot-screen",
                "--show-pointer",
                "true",
                "--path",
                "/tmp/shot.png"
            ]
        );
    }

    #[test]
    fn window_arguments_include_id_when_known() {
        let backend = NiriCapture::new();
        let request =
            CaptureRequest::new(CaptureMode::Window { id: Some(17) }, "/tmp/shot.png").unwrap();
        let args = backend.arguments(&request);
        assert_eq!(
            args,
            vec![
                "msg",
                "action",
                "screenshot-window",
                "--id",
                "17",
                "--show-pointer",
                "false",
                "--path",
                "/tmp/shot.png"
            ]
        );
    }

    #[test]
    fn region_arguments_use_the_screenshot_ui() {
        let backend = NiriCapture::new();
        let request = CaptureRequest::new(CaptureMode::Region, "/tmp/region.png").unwrap();
        let args = backend.arguments(&request);
        assert_eq!(args[2], "screenshot");
    }

    #[test]
    fn picked_color_parses_niri_json() {
        let color = parse_picked_color(br#"{"rgb":[0.0,0.5019608,1.0]}"#).unwrap();
        assert_eq!(color, Color::new(0, 128, 255));
        assert!(matches!(
            parse_picked_color(b"null").unwrap_err(),
            Error::NoColor
        ));
        assert!(parse_picked_color(b"{}").is_err());
        assert!(parse_picked_color(b"not json").is_err());
    }
}
