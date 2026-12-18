//! /api/update: looking for a new version of the app and installing it. PC only.
use super::api::app_error;
use super::security::is_local;
use super::{blocking, Ctx};
use crate::application::updater::{Phase, UpdateStatus};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use std::time::Duration;

fn answer(s: UpdateStatus) -> Response {
    let (phase, error) = match s.phase {
        Phase::Idle => ("idle", None),
        Phase::UpToDate => ("latest", None),
        Phase::Available => ("available", None),
        Phase::Downloading => ("downloading", None),
        Phase::Restarting => ("restarting", None),
        Phase::Failed(e) => ("failed", Some(e)),
    };
    Json(json!({
        "current": s.current.to_string(), "phase": phase, "error": error, "downloaded": s.downloaded,
        "latest": s.release.as_ref().map(|r| r.version.to_string()), "size": s.release.as_ref().map(|r| r.size),
    }))
    .into_response()
}

pub async fn status(State(ctx): State<Ctx>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    answer(ctx.updater.status())
}

pub async fn check(State(ctx): State<Ctx>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let u = ctx.updater.clone();
    match blocking(move || u.check()).await {
        Ok(s) => answer(s),
        Err(r) => r,
    }
}

/// Starts the update and answers at once; the page follows it with `status`.
pub async fn install(State(ctx): State<Ctx>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let release = match ctx.updater.begin() {
        Ok(r) => r,
        Err(e) => return app_error(e),
    };
    let c = ctx.clone();
    tokio::task::spawn_blocking(move || {
        if c.updater.run(&release) {
            std::thread::sleep(Duration::from_millis(1200)); // the page gets to see "restarting"
            c.desktop.quit();
        }
    });
    answer(ctx.updater.status())
}
