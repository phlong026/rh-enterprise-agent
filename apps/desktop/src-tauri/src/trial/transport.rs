//! 试用版只连数值回环地址，不读系统代理、DNS、用户凭据或重定向。
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_json_no_redirect_no_partial_no_unbounded_data() {
        let good = b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\n{\"a\":1}";
        assert_eq!(response(good).unwrap()["a"], 1);
        let chunked=b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n";
        assert_eq!(response(chunked).unwrap()["a"], 1);
        assert!(response(&good[..good.len() - 1]).is_err());
        assert!(response(&chunked[..chunked.len() - 1]).is_err());
        assert!(response(b"HTTP/1.1 302 Found\r\nLocation: http://localhost\r\n\r\n{}").is_err());
        assert!(
            !response(b"HTTP/1.1 401 Error\r\n\r\nsecret")
                .unwrap_err()
                .contains("secret")
        );
        assert!(
            response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 1\r\n\r\n{}")
                .is_err()
        );
        assert!(
            response(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\n{}"
            )
            .is_err()
        );
        assert!(
            response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nFFFFFFFFFFFFFFFF\r\n")
                .is_err()
        );
        assert!(response(&vec![b' '; LIMIT + 1]).is_err());
    }

    #[test]
    fn loopback_only_builds_fixed_requests() {
        assert!(request(11, "/v1/policy", None, None, 5, || false).is_err());
        assert!(
            request(
                19080,
                "/v1/auth/issue",
                Some("token\nhidden"),
                None,
                5,
                || false
            )
            .is_err()
        );
        assert!(request(19080, "//host/", None, None, 5, || false).is_err());
        assert!(
            request(19080, "/v1/policy", None, None, 5, || true)
                .unwrap_err()
                .contains("取消")
        );
    }
}

use serde_json::Value;
use std::{
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    time::{Duration, Instant},
};

const LIMIT: usize = 256 * 1024;
const BAD: &str = "本机服务响应不完整或格式不受支持";
const IO: &str = "本机连接中断。请先核对请求状态，系统不会自动重发";
const CANCEL: &str = "本次请求已取消";

fn split_line(bytes: &[u8]) -> Result<(&str, &[u8]), String> {
    let n = bytes.windows(2).position(|s| s == b"\r\n").ok_or(BAD)?;
    if n > 8192 {
        return Err(BAD.into());
    }
    Ok((
        std::str::from_utf8(&bytes[..n]).map_err(|_| BAD)?,
        &bytes[n + 2..],
    ))
}

fn response(raw: &[u8]) -> Result<Value, String> {
    if raw.len() > LIMIT {
        return Err("本机服务响应过大".into());
    }
    let (status, mut rest) = split_line(raw)?;
    let mut parts = status.split_ascii_whitespace();
    if !matches!(parts.next(), Some("HTTP/1.0" | "HTTP/1.1")) {
        return Err(BAD.into());
    }
    match parts.next() {
        Some("200" | "201") => {}
        Some("401" | "403") => return Err("访问已被拒绝，请核对配对、设备、岗位及授权".into()),
        Some("404") => return Err("未找到对应服务或原始请求".into()),
        Some("409" | "402" | "429") => {
            return Err("请求被限制，请核对原始记录、额度及模型状态".into());
        }
        _ => return Err("本机服务未成功返回结果，请检查配置或查询原请求".into()),
    }
    let mut len = None;
    let mut chunked = false;
    loop {
        let (line, tail) = split_line(rest)?;
        rest = tail;
        if line.is_empty() {
            break;
        }
        let (k, v) = line.split_once(':').ok_or(BAD)?;
        match k.to_ascii_lowercase().as_str() {
            "content-length" if len.is_none() && !chunked => {
                len = Some(v.trim().parse::<usize>().map_err(|_| BAD)?)
            }
            "transfer-encoding"
                if v.trim().eq_ignore_ascii_case("chunked") && !chunked && len.is_none() =>
            {
                chunked = true
            }
            "content-length" | "transfer-encoding" | "content-encoding" => return Err(BAD.into()),
            _ => {}
        }
    }
    if len.is_some_and(|n| n != rest.len()) {
        return Err(BAD.into());
    }
    let mut decoded = Vec::new();
    if chunked {
        loop {
            let (line, tail) = split_line(rest)?;
            let size = usize::from_str_radix(line, 16).map_err(|_| BAD)?;
            if size > LIMIT || tail.len() < size + 2 || tail[size..size + 2] != *b"\r\n" {
                return Err(BAD.into());
            }
            if size == 0 {
                if tail.len() != 2 {
                    return Err(BAD.into());
                }
                break;
            }
            decoded.extend_from_slice(&tail[..size]);
            rest = &tail[size + 2..];
        }
        rest = &decoded;
    }
    serde_json::from_slice(rest).map_err(|_| BAD.into())
}

/// 只接受宿主生成的固定 API 路径和小型 JSON，不解析 URL。调用方决定是否获得授权。
pub(super) fn request(
    port: u16,
    path: &str,
    token: Option<&str>,
    data: Option<&Value>,
    seconds: u64,
    cancelled: impl Fn() -> bool,
) -> Result<Value, String> {
    if port < 1024
        || !path.starts_with("/v1/")
        || path.len() > 512
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-_:?=&".contains(&b))
        || token.is_some_and(|s| {
            s.is_empty() || s.len() > 1024 || !s.bytes().all(|b| b.is_ascii_graphic())
        })
    {
        return Err("本机服务配置无效".into());
    }
    let body = data.map(|v| v.to_string()).unwrap_or_default();
    if body.len() > 16 * 1024 {
        return Err("请求内容超限".into());
    }
    let auth = token
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let method = if data.is_some() { "POST" } else { "GET" };
    let bytes = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nAccept: application/json\r\n{auth}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    if cancelled() {
        return Err(CANCEL.into());
    }
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|_| format!("无法连接本机服务 127.0.0.1:{port}，请检查服务和端口"))?;
    tcp.set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|_| IO)?;
    tcp.set_read_timeout(Some(Duration::from_millis(250)))
        .map_err(|_| IO)?;
    if cancelled() {
        return Err(CANCEL.into());
    }
    tcp.write_all(bytes.as_bytes()).map_err(|_| IO)?;
    let mut result = Vec::new();
    let start = Instant::now();
    let mut buf = [0; 8192];
    while start.elapsed() < Duration::from_secs(seconds) {
        if cancelled() {
            return Err(CANCEL.into());
        }
        match tcp.read(&mut buf) {
            Ok(0) => return response(&result),
            Ok(n) if result.len() + n <= LIMIT => result.extend_from_slice(&buf[..n]),
            Ok(_) => return Err("本机服务响应过大".into()),
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => return Err(IO.into()),
        }
    }
    Err("本机服务超时。请先核对请求状态，系统不会自动重发".into())
}
