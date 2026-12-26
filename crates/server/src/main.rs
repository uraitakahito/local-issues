//! local-issues の server を起こす binary（image の中の /local-issues-server）。
//! - 引数無しで server として起きる。DB の path は `LOCAL_ISSUES_DB`（既定 `/data/local-issues.db`）、待ち受ける所は
//!   `LOCAL_ISSUES_LISTEN`（既定 `0.0.0.0:8080`）と、container の中だけの口 `LOCAL_ISSUES_ADMIN_SOCKET`（既定 `/run/local-issues/admin.sock`）。
//!   出してよい owner の一覧の行がまだ無ければ、`LOCAL_ISSUES_ALLOWED_OWNERS`（`,` 区切り）を入れる。
//! - `local-issues-server allowed-owners set <名…>` は CLI: 動いている server の container の中の口へ一覧を送り、前と今の一覧を JSON で出す。
//! - 止める合図（SIGTERM・SIGINT）で新しい問い合わせを断り、走っている物を終えてから閉じる。
use std::future::IntoFuture;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use local_issues::db::Db;
use local_issues::{REQUEST_TIMEOUT, admin, app};
use tokio::signal::unix::{SignalKind, signal};

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => {}
        Some("allowed-owners") if args.get(1).map(String::as_str) == Some("set") => {
            return match admin::send_allowed_owners(Path::new(&socket_path()), &args[2..]).await {
                Ok(answer) => {
                    println!("{answer}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("local-issues: {e}");
                    ExitCode::FAILURE
                }
            };
        }
        Some(_) => {
            eprintln!(
                "使い方: local-issues-server（server として起きる。LOCAL_ISSUES_DB・LOCAL_ISSUES_LISTEN・LOCAL_ISSUES_ADMIN_SOCKET・LOCAL_ISSUES_ALLOWED_OWNERS で決める）\n使い方: local-issues-server allowed-owners set <名…>（container の中で、出してよい owner の一覧を置き換える）"
            );
            return ExitCode::from(2);
        }
    }
    // 色の制御字は付けない（container の log を grep で読むため。端末に出すことは無い）。
    tracing_subscriber::fmt()
        .with_target(false)
        .with_ansi(false)
        .init();
    match serve().await {
        Ok(()) => {
            tracing::info!("local-issues stopped");
            ExitCode::SUCCESS
        }
        Err(e) => {
            tracing::error!("local-issues: {e}");
            ExitCode::FAILURE
        }
    }
}

/// container の中の口の socket の path。
fn socket_path() -> String {
    std::env::var("LOCAL_ISSUES_ADMIN_SOCKET").unwrap_or_else(|_| admin::DEFAULT_SOCKET.to_owned())
}

/// 起きて、止める合図まで受け続ける。
async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let path =
        std::env::var("LOCAL_ISSUES_DB").unwrap_or_else(|_| "/data/local-issues.db".to_owned());
    let listen = std::env::var("LOCAL_ISSUES_LISTEN").unwrap_or_else(|_| "0.0.0.0:8080".to_owned());
    // container の中では PID 1 になる。PID 1 は、受け口を作らないと止める合図を無視するので、DB を開く前に作る。
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    let db = Arc::new(Db::open(Path::new(&path)).await?);
    // 出してよい owner の一覧の行がまだ無ければ、初めの値を入れる（名は秘密でないので記録に出す）。
    if let Ok(list) = std::env::var("LOCAL_ISSUES_ALLOWED_OWNERS") {
        match local_issues::outbound::seed_allowed_owners(&db, &list).await? {
            Some(names) => tracing::info!("allowed owners seeded: {}", names.join(",")),
            None => tracing::info!("allowed owners kept (already set)"),
        }
    }
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    let socket = socket_path();
    // 一覧を書けない server を黙って起こさない（作れない時は訳を出して落ちる）。
    let admin_listener = admin::bind(Path::new(&socket)).await.map_err(|e| {
        format!("container の中の口の socket（{socket}）を作れない（LOCAL_ISSUES_ADMIN_SOCKET で替えられる）: {e}")
    })?;
    // 待ち受けた所を出す（port を 0 にして空いた port を取らせた時も、取れた port が読める）。
    tracing::info!(
        "local-issues {} listen={} db={}",
        env!("CARGO_PKG_VERSION"),
        listener.local_addr()?,
        path
    );
    // 止める合図か、どちらかの口の終わり（誤り・panic）で、もう一方にも止めを送り、両方が終わってから DB を閉じる。
    let (stop, stopped) = tokio::sync::watch::channel(());
    let wait_stop = |mut stopped: tokio::sync::watch::Receiver<()>| async move {
        let _ = stopped.changed().await;
    };
    let mut admin_server = tokio::spawn(
        axum::serve(
            admin_listener,
            admin::admin_app(db.clone(), REQUEST_TIMEOUT),
        )
        .with_graceful_shutdown(wait_stop(stopped.clone()))
        .into_future(),
    );
    let mut tcp_server = tokio::spawn(
        axum::serve(listener, app(db.clone()))
            .with_graceful_shutdown(wait_stop(stopped))
            .into_future(),
    );
    // 先に終わった口の結び（合図なら両方 None）。終わった JoinHandle は 2 度待てないので、ここで受けた結びを使う。
    let (mut tcp, mut admin) = (None, None);
    let early = tokio::select! {
        _ = term.recv() => { tracing::info!("signal SIGTERM"); None }
        _ = int.recv() => { tracing::info!("signal SIGINT"); None }
        r = &mut tcp_server => { tcp = Some(r); Some("TCP の口") }
        r = &mut admin_server => { admin = Some(r); Some("container の中の口") }
    };
    let _ = stop.send(());
    let tcp = match tcp {
        Some(r) => r,
        None => tcp_server.await,
    };
    let admin = match admin {
        Some(r) => r,
        None => admin_server.await,
    };
    db.close().await;
    tcp??;
    admin??;
    if let Some(which) = early {
        return Err(format!("{which}が、止める合図の前に終わった").into());
    }
    Ok(())
}
