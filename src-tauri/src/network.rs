//! Connectivity diagnostics for muse.ai / auth.muse.ai.
//! Requests go through the system network path (TUN transparently, or the
//! proxy from the environment). We never configure a forced-direct route.

use serde::Serialize;
use std::time::{Duration, Instant};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EndpointResult {
    pub host: String,
    pub ok: bool,
    pub status: Option<u16>,
    pub error: Option<String>,
    pub elapsed_ms: u128,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkReport {
    pub muse_ai: EndpointResult,
    pub auth_muse_ai: EndpointResult,
    pub conclusion: String,
}

async fn probe(client: &reqwest::Client, host: &str) -> EndpointResult {
    let started = Instant::now();
    let url = format!("https://{host}/");
    match client.get(&url).send().await {
        Ok(resp) => EndpointResult {
            host: host.into(),
            ok: true,
            status: Some(resp.status().as_u16()),
            error: None,
            elapsed_ms: started.elapsed().as_millis(),
        },
        Err(e) => EndpointResult {
            host: host.into(),
            ok: false,
            status: None,
            error: Some(if e.is_timeout() { "连接超时".into() } else { e.to_string() }),
            elapsed_ms: started.elapsed().as_millis(),
        },
    }
}

pub fn conclusion(muse_ok: bool, auth_ok: bool) -> String {
    match (muse_ok, auth_ok) {
        (true, true) => "网络正常：muse.ai 与登录服务 auth.muse.ai 都可达，可以正常登录。".into(),
        (true, false) => "muse.ai 可达，但登录服务 auth.muse.ai 不通，登录会一直转圈。请确认系统代理 / TUN 已开启并能覆盖 auth.muse.ai。".into(),
        (false, true) => "登录服务可达，但 muse.ai 不通。请确认系统代理 / TUN 已开启。".into(),
        (false, false) => "两个域名都不通。请先确认网络连接，并开启系统代理 / TUN 后重试。".into(),
    }
}

pub async fn check_network() -> Result<NetworkReport, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let muse_ai = probe(&client, "muse.ai").await;
    let auth_muse_ai = probe(&client, "auth.muse.ai").await;
    let conclusion = conclusion(muse_ai.ok, auth_muse_ai.ok);
    Ok(NetworkReport { muse_ai, auth_muse_ai, conclusion })
}

#[cfg(test)]
mod tests {
    use super::conclusion;
    #[test]
    fn conclusions_cover_all_cases() {
        assert!(conclusion(true, true).contains("正常"));
        assert!(conclusion(true, false).contains("auth.muse.ai"));
        assert!(conclusion(false, false).contains("系统代理"));
    }
}
