//! grim + slurp 兜底后端。
//!
//! 只覆盖屏幕/区域截图和取色；grim 没有“截取某个窗口”的等价命令，
//! 窗口模式返回 [`Error::Unsupported`]，由调用方提示安装 niri 会话。

use std::path::PathBuf;

use crate::{
    run, timeout_for, validate_request, wait_for_file, CaptureBackend, CaptureMode, CaptureRequest,
    Color, Error, Result,
};

/// grim/slurp 适配。
#[derive(Debug, Clone)]
pub struct GrimCapture {
    grim: String,
    slurp: String,
}

impl Default for GrimCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl GrimCapture {
    pub fn new() -> Self {
        Self {
            grim: "grim".to_string(),
            slurp: "slurp".to_string(),
        }
    }

    pub fn with_programs(grim: impl Into<String>, slurp: impl Into<String>) -> Self {
        Self {
            grim: grim.into(),
            slurp: slurp.into(),
        }
    }

    fn grim_args(&self, request: &CaptureRequest, geometry: Option<&str>) -> Vec<String> {
        let mut args = Vec::new();
        if request.show_pointer {
            args.push("-c".to_string());
        }
        if let Some(geometry) = geometry {
            args.push("-g".to_string());
            args.push(geometry.to_string());
        }
        args.push("-t".to_string());
        args.push("png".to_string());
        args.push(request.path.to_string_lossy().into_owned());
        args
    }

    fn slurp_geometry(&self, args: &[&str]) -> Result<String> {
        let output = run(
            &self.slurp,
            &args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>(),
        )?;
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if text.is_empty() {
            return Err(Error::Parse("slurp 没有返回区域".to_string()));
        }
        Ok(text)
    }
}

impl CaptureBackend for GrimCapture {
    fn name(&self) -> &'static str {
        "grim"
    }

    fn capture(&self, request: &CaptureRequest) -> Result<PathBuf> {
        validate_request(request)?;
        let geometry = match request.mode {
            CaptureMode::Screen => None,
            CaptureMode::Region => Some(self.slurp_geometry(&[])?),
            CaptureMode::Window { .. } => {
                return Err(Error::Unsupported("grim 不支持窗口截图；请使用 niri 会话"))
            }
        };
        run(&self.grim, &self.grim_args(request, geometry.as_deref()))?;
        wait_for_file(&request.path, timeout_for(request.mode))?;
        Ok(request.path.clone())
    }

    fn pick_color(&self) -> Result<Color> {
        let point = self.slurp_geometry(&["-p"])?;
        let point = point.split_whitespace().next().unwrap_or(&point);
        let (x, y) = point
            .split_once(',')
            .ok_or_else(|| Error::Parse(format!("slurp -p 输出无法解析：{point}")))?;
        let x: i64 = x
            .trim()
            .parse()
            .map_err(|_| Error::Parse(format!("取色坐标 x 无效：{x}")))?;
        let y: i64 = y
            .trim()
            .parse()
            .map_err(|_| Error::Parse(format!("取色坐标 y 无效：{y}")))?;

        let output = run(
            &self.grim,
            &[
                "-g".to_string(),
                format!("{x},{y} 1x1"),
                "-t".to_string(),
                "ppm".to_string(),
                "-".to_string(),
            ],
        )?;
        parse_ppm(&output.stdout)
    }
}

/// 解析 P6 PPM（grim 取色输出）。只接受 8-bit 通道。
fn parse_ppm(data: &[u8]) -> Result<Color> {
    let mut position = 0;
    let magic =
        next_token(data, &mut position).ok_or_else(|| Error::Parse("PPM 为空".to_string()))?;
    if magic != b"P6" {
        return Err(Error::Parse(format!(
            "不是 P6 PPM：{}",
            String::from_utf8_lossy(magic)
        )));
    }
    let width = parse_number(next_token(data, &mut position), "宽度")?;
    let height = parse_number(next_token(data, &mut position), "高度")?;
    let max = parse_number(next_token(data, &mut position), "maxval")?;
    if width != 1 || height != 1 {
        return Err(Error::Parse(format!("取色 PPM 不是 1x1：{width}x{height}")));
    }
    if max != 255 {
        return Err(Error::Parse(format!("不支持的 PPM maxval：{max}")));
    }
    // maxval 后面恰好一个空白（可能是 CRLF）。
    if data.get(position) == Some(&b'\r') {
        position += 1;
    }
    if data.get(position) == Some(&b'\n') || data.get(position) == Some(&b' ') {
        position += 1;
    }
    let pixel = data
        .get(position..position + 3)
        .ok_or_else(|| Error::Parse("PPM 像素数据不足".to_string()))?;
    Ok(Color::new(pixel[0], pixel[1], pixel[2]))
}

fn parse_number(token: Option<&[u8]>, field: &str) -> Result<u32> {
    let token = token.ok_or_else(|| Error::Parse(format!("PPM 缺少 {field}")))?;
    std::str::from_utf8(token)
        .ok()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| Error::Parse(format!("PPM {field} 无效")))
}

/// 跳过空白与 `#` 注释，返回下一个 token。
fn next_token<'a>(data: &'a [u8], position: &mut usize) -> Option<&'a [u8]> {
    while *position < data.len() {
        if data[*position].is_ascii_whitespace() {
            *position += 1;
        } else if data[*position] == b'#' {
            while *position < data.len() && data[*position] != b'\n' {
                *position += 1;
            }
        } else {
            break;
        }
    }
    let start = *position;
    while *position < data.len() && !data[*position].is_ascii_whitespace() {
        *position += 1;
    }
    if start == *position {
        None
    } else {
        Some(&data[start..*position])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grim_arguments_respect_pointer_and_geometry() {
        let backend = GrimCapture::new();
        let request = CaptureRequest::new(CaptureMode::Screen, "/tmp/shot.png")
            .unwrap()
            .show_pointer(true);
        assert_eq!(
            backend.grim_args(&request, None),
            vec!["-c", "-t", "png", "/tmp/shot.png"]
        );
        assert_eq!(
            backend.grim_args(&request, Some("0,0 100x100")),
            vec!["-c", "-g", "0,0 100x100", "-t", "png", "/tmp/shot.png"]
        );
    }

    #[test]
    fn ppm_pixel_is_parsed() {
        let ppm = b"P6\n# generated\n1 1\n255\n\x12\x34\x56";
        assert_eq!(parse_ppm(ppm).unwrap(), Color::new(0x12, 0x34, 0x56));
    }

    #[test]
    fn ppm_rejects_bad_input() {
        assert!(parse_ppm(b"P3\n1 1\n255\n0 0 0").is_err());
        assert!(parse_ppm(b"P6\n2 1\n255\nabc").is_err());
        assert!(parse_ppm(b"P6\n1 1\n255\nab").is_err());
    }
}
