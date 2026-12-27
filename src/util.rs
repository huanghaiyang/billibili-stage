//! 通用工具：时间、数量与时长格式化、HTML 清理、数据目录解析。

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 把 `12345678` 格式化为 `1234.6万`，把 `987654321` 格式化为 `9.9亿`。
pub fn format_count(n: u64) -> String {
    if n >= 100_000_000 {
        format!("{:.1}亿", n as f64 / 100_000_000.0)
    } else if n >= 10_000 {
        let w = n as f64 / 10_000.0;
        if w >= 100.0 {
            format!("{w:.0}万")
        } else {
            format!("{w:.1}万")
        }
    } else {
        n.to_string()
    }
}

pub fn format_duration(secs: u32) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn format_time_f64(secs: f64) -> String {
    let secs = secs.max(0.0) as u32;
    format_duration(secs)
}

pub fn format_relative(ts: i64) -> String {
    let now = now_ts();
    let d = now - ts;
    if d < 0 {
        return "刚刚".into();
    }
    if d < 60 {
        "刚刚".into()
    } else if d < 3600 {
        format!("{} 分钟前", d / 60)
    } else if d < 86_400 {
        format!("{} 小时前", d / 3600)
    } else if d < 86_400 * 30 {
        format!("{} 天前", d / 86_400)
    } else if d < 86_400 * 365 {
        format!("{} 个月前", d / (86_400 * 30))
    } else {
        format!("{} 年前", d / (86_400 * 365))
    }
}

/// 去掉搜索接口标题里的 `<em class="keyword">` 等标签，并还原常见 HTML 实体。
pub fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&#x27;", "'")
}

/// 去掉简介中的 B 站 BV/av 链接与多余空白，保留可读文本。
pub fn clean_desc(input: &str) -> String {
    let trimmed = input.trim();
    let mut lines: Vec<&str> = Vec::new();
    for line in trimmed.lines() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        lines.push(l);
        if lines.len() >= 6 {
            break;
        }
    }
    let joined = lines.join("\n");
    if joined.chars().count() > 260 {
        let mut s: String = joined.chars().take(260).collect();
        s.push('…');
        s
    } else {
        joined
    }
}

/// 规范化图片地址：补全协议，`//` 开头加 `https:`，http 换成 https。
pub fn normalize_pic(pic: &str) -> String {
    let p = pic.trim();
    if p.is_empty() {
        return String::new();
    }
    if let Some(rest) = p.strip_prefix("//") {
        format!("https://{rest}")
    } else if let Some(rest) = p.strip_prefix("http://") {
        format!("https://{rest}")
    } else {
        p.to_string()
    }
}

/// 项目运行数据目录：开发时在 `.runtime/data`，发布版在 exe 同级的 `data`。
pub fn resolve_data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("BILISTAGE_DATA_DIR") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    if cfg!(debug_assertions) {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime").join("data")
    } else if let Ok(exe) = std::env::current_exe() {
        exe.parent().map(|p| p.join("data")).unwrap_or_else(|| PathBuf::from("data"))
    } else {
        PathBuf::from("data")
    }
}

/// 数据目录的上级运行目录（放 tmp / webview2 等），避免写入 C 盘临时目录。
pub fn runtime_dir(data_dir: &std::path::Path) -> PathBuf {
    data_dir
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| data_dir.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts() {
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(12_345), "1.2万");
        assert_eq!(format_count(1_234_567), "123万");
        assert_eq!(format_count(120_000_000), "1.2亿");
    }

    #[test]
    fn durations() {
        assert_eq!(format_duration(9), "00:09");
        assert_eq!(format_duration(189), "03:09");
        assert_eq!(format_duration(3723), "1:02:03");
        assert_eq!(format_time_f64(65.9), "01:05");
    }

    #[test]
    fn html_stripper() {
        assert_eq!(strip_html("少儿<em class=\"keyword\">编程</em>入门"), "少儿编程入门");
        assert_eq!(strip_html("A &amp; B &lt;3"), "A & B <3");
    }

    #[test]
    fn pictures() {
        assert_eq!(normalize_pic("//i0.hdslb.com/a.jpg"), "https://i0.hdslb.com/a.jpg");
        assert_eq!(normalize_pic("http://i0.hdslb.com/a.jpg"), "https://i0.hdslb.com/a.jpg");
        assert_eq!(normalize_pic("https://x/y.jpg"), "https://x/y.jpg");
        assert_eq!(normalize_pic(""), "");
    }

    #[test]
    fn relative_time_is_readable() {
        assert_eq!(format_relative(now_ts() - 10), "刚刚");
        assert_eq!(format_relative(now_ts() - 7200), "2 小时前");
    }
}