use aerop::*;
use std::sync::Arc;
#[tokio::test]
async fn protected_reload() -> anyhow::Result<()> {
    let (id, _) = identity::pair("localhost")?;
    let s = Arc::new(Server::bind("127.0.0.1:0".parse()?, id, Policy::default())?);
    let token = control::random()?;
    #[cfg(windows)]
    let name = format!(r"\\.\pipe\aerop-test-{}", std::process::id());
    #[cfg(unix)]
    let name = format!("./aerop-test-{}.sock", std::process::id());
    let path = name.clone();
    let handle = tokio::spawn(async move { control::listen(&path, s, token).await });
    tokio::time::sleep(std::time::Duration::from_millis(75)).await;
    assert!(control::call(&name, &[0; 32], "status").await.is_err());
    assert!(
        control::call(&name, &token, "status")
            .await?
            .contains("sessions")
    );
    assert!(
        control::call(&name, &token, r#"reload {"targets":["0.0.0.0:0"]}"#)
            .await?
            .contains("error")
    );
    assert!(
        control::call(&name, &token, r#"reload {"targets":["127.0.0.1:9"]}"#)
            .await?
            .contains("true")
    );
    handle.abort();
    let _ = handle.await;
    #[cfg(unix)]
    assert!(!std::path::Path::new(&name).exists());
    Ok(())
}
