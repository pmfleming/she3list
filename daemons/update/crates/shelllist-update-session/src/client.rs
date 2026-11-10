//! Session transport only. Consumers never open update storage.
use crate::{
    model::UpdateState,
    service::{BUS, INTERFACE, PATH},
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;

pub async fn call(method: &str, params: Value) -> Result<Value> {
    tokio::time::timeout(std::time::Duration::from_secs(6), async {
        let connection = zbus::Connection::session().await?;
        let proxy = zbus::Proxy::new(&connection, BUS, PATH, INTERFACE).await?;
        let reply: String = proxy.call("Call", &(method, params.to_string())).await?;
        ensure!(
            reply.len() <= 2 * 1024 * 1024,
            "Update reply exceeds size limit"
        );
        Ok(serde_json::from_str(&reply)?)
    })
    .await
    .context("Update service timed out")?
}

pub async fn refresh() -> Result<UpdateState> {
    let reply = call("updates.refresh", serde_json::json!({})).await?;
    ensure!(reply["ok"] == true, "{}", reply["error"]["message"]);
    Ok(serde_json::from_value(reply["data"]["updates"].clone())?)
}

pub async fn open(run: &str, token: Option<&str>) -> Result<()> {
    tokio::time::timeout(std::time::Duration::from_secs(6), async {
        let connection = zbus::Connection::session().await?;
        let proxy = zbus::Proxy::new(&connection, BUS, PATH, INTERFACE).await?;
        proxy
            .call::<_, _, ()>("Open", &(run, token.unwrap_or_default()))
            .await?;
        Ok(())
    })
    .await
    .context("Update launcher timed out")?
}
