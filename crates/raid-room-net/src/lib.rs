//! 通信の約束。
//!
//! API を使うクレート（sheets・fflogs）は、ここの [`Request`] を作って [`Http`] に渡し、返ってきた
//! [`Response`] を読むだけにする。実際に送る部分はデスクトップ（[`NativeHttp`]、`native` 機能）と
//! Web（`fetch`。まだない）で差し替える。こうしておくと、sheets・fflogs の処理を Web でもそのまま使える。

#[cfg(feature = "native")]
pub mod loopback;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 送る内容
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Self { method: Method::Get, url: url.into(), headers: Vec::new(), body: Vec::new() }
    }

    pub fn post(url: impl Into<String>) -> Self {
        Self { method: Method::Post, url: url.into(), headers: Vec::new(), body: Vec::new() }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    pub fn bearer(self, token: &str) -> Self {
        self.header("Authorization", format!("Bearer {token}"))
    }

    pub fn json(self, body: &str) -> Self {
        let mut r = self.header("Content-Type", "application/json");
        r.body = body.as_bytes().to_vec();
        r
    }

    pub fn form(self, body: &str) -> Self {
        let mut r = self.header("Content-Type", "application/x-www-form-urlencoded");
        r.body = body.as_bytes().to_vec();
        r
    }
}

/// 返ってきた内容
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// 送れなかった（つながらない、TLS の失敗など）。HTTP の失敗（404 など）は [`Response`] で返す
#[derive(Debug, Clone, PartialEq)]
pub struct NetError(pub String);

impl std::fmt::Display for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NetError {}

/// 箱に入れた Future。Web（`fetch`）の Future はスレッドをまたげないので、Web では `Send` を求めない
#[cfg(not(target_family = "wasm"))]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
#[cfg(target_family = "wasm")]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// スレッドをまたいで共有できるか（Web では問わない）
#[cfg(not(target_family = "wasm"))]
pub trait MaybeSend: Send + Sync {}
#[cfg(not(target_family = "wasm"))]
impl<T: Send + Sync> MaybeSend for T {}
#[cfg(target_family = "wasm")]
pub trait MaybeSend {}
#[cfg(target_family = "wasm")]
impl<T> MaybeSend for T {}

/// 送り方
pub trait Http: MaybeSend {
    fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>>;

    /// 送り直す前に待つ。待ち方を持たない送り方では、待たずに戻る
    fn wait(&self, _secs: f32) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

pub type SharedHttp = Arc<dyn Http>;

/// 今の時刻（UNIX 時間の秒）。Web では `std::time::SystemTime` が使えないので、ブラウザの時計を使う
pub fn now_secs() -> u64 {
    #[cfg(not(target_family = "wasm"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
    }
    #[cfg(target_family = "wasm")]
    {
        (js_sys::Date::now() / 1000.0) as u64
    }
}

// ─── デスクトップ版の送り方 ───

/// ureq で送る（ブロッキング。GPUI の裏のスレッドや CLI から使う）
#[cfg(feature = "native")]
#[derive(Clone)]
pub struct NativeHttp {
    agent: ureq::Agent,
}

#[cfg(feature = "native")]
impl Default for NativeHttp {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            // OS 標準の TLS と証明書ストアを使う（Windows は SChannel。独自 CA のプロキシ環境にも対応）
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .build()
            .into();
        Self { agent }
    }
}

#[cfg(feature = "native")]
impl NativeHttp {
    pub fn shared() -> SharedHttp {
        Arc::new(Self::default())
    }

    fn send_blocking(&self, req: Request) -> Result<Response, NetError> {
        let err = |e: ureq::Error| NetError(e.to_string());
        let mut resp = match req.method {
            Method::Get => {
                let mut b = self.agent.get(&req.url);
                for (k, v) in &req.headers {
                    b = b.header(k, v);
                }
                b.call().map_err(err)?
            }
            Method::Post => {
                let mut b = self.agent.post(&req.url);
                for (k, v) in &req.headers {
                    b = b.header(k, v);
                }
                if req.body.is_empty() { b.send_empty() } else { b.send(&req.body[..]) }.map_err(err)?
            }
        };
        let status = resp.status().as_u16();
        let body = resp.body_mut().with_config().limit(64 * 1024 * 1024).read_to_vec().map_err(err)?;
        Ok(Response { status, body })
    }
}

#[cfg(feature = "native")]
impl Http for NativeHttp {
    fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>> {
        Box::pin(async move { self.send_blocking(req) })
    }

    // 送るのと同じく、裏のスレッドを止めて待つ
    fn wait(&self, secs: f32) -> BoxFuture<'_, ()> {
        Box::pin(async move { std::thread::sleep(std::time::Duration::from_secs_f32(secs)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_requests() {
        let r = Request::post("https://example.com/x").bearer("tok").json("{}");
        assert_eq!(r.method, Method::Post);
        assert_eq!(r.headers, vec![("Authorization".into(), "Bearer tok".into()), ("Content-Type".into(), "application/json".into())]);
        assert_eq!(r.body, b"{}");
        assert!(Response { status: 204, body: vec![] }.ok());
        assert!(!Response { status: 404, body: vec![] }.ok());
    }
}
