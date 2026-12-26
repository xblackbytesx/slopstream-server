//! Home: the person's account at a glance. What their library holds, where
//! they left off, their devices and their sign-ins, each a step from the
//! page that manages it.

use askama::Template;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use chrono::Timelike;
use slopstream_core::wire::{FAVORITES, WatchState};

use super::devices::{self, TokenRow};
use super::library_pages::ago_ms;
use super::services_page::{self, ServiceRow};
use super::session::WebUser;
use super::{Nav, html};
use crate::AppState;
use crate::error::WebError;
use crate::library;

/// How many videos "Where you left off" shows.
const RECENT: i64 = 6;

pub struct Counts {
    pub channels: i64,
    pub favorites: i64,
    pub later: i64,
    pub playlists: i64,
    pub favorite_videos: i64,
    /// Started, not finished.
    pub started: i64,
    pub watched: i64,
}

pub struct Recent {
    pub source: String,
    pub title: String,
    pub channel: String,
    pub thumbnail_url: Option<String>,
    pub when: String,
    pub progress: Option<u8>,
}

#[derive(Template)]
#[template(path = "home.html")]
struct HomePage {
    nav: Nav,
    greeting: &'static str,
    first_name: String,
    counts: Counts,
    recent: Vec<Recent>,
    devices: Vec<TokenRow>,
    open: usize,
    services: Vec<ServiceRow>,
    server: String,
}

pub async fn page(State(st): State<AppState>, user: WebUser, headers: HeaderMap) -> Result<Response, WebError> {
    let (channels, favorites, later, started, watched, playlists, favorite_videos): (i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM subscriptions WHERE user_id = $1 AND deleted_at IS NULL),
           (SELECT count(*) FROM subscriptions WHERE user_id = $1 AND deleted_at IS NULL AND favorite),
           (SELECT count(*) FROM watch_later WHERE user_id = $1 AND deleted_at IS NULL),
           (SELECT count(*) FROM watch_state WHERE user_id = $1 AND deleted_at IS NULL AND NOT watched AND position_ms > 0),
           (SELECT count(*) FROM watch_state WHERE user_id = $1 AND deleted_at IS NULL AND watched),
           (SELECT count(*) FROM playlists WHERE user_id = $1 AND deleted_at IS NULL),
           (SELECT count(*) FROM playlist_items WHERE user_id = $1 AND deleted_at IS NULL AND playlist_id = $2)",
    )
    .bind(user.id)
    .bind(FAVORITES)
    .fetch_one(&st.pool)
    .await?;
    let recent =
        library::recent::<WatchState>(&st.pool, user.id, "NOT watched AND position_ms > 0", "updated_at DESC", RECENT)
            .await?
            .into_iter()
            .map(|r| Recent {
                when: ago_ms(r.updated_at),
                progress: (r.duration_ms > 0).then(|| ((r.position_ms.min(r.duration_ms) * 100) / r.duration_ms) as u8),
                title: r.title.unwrap_or_else(|| r.remote_id.clone()),
                channel: r.channel_name.unwrap_or_default(),
                thumbnail_url: r.thumbnail_url,
                source: r.source,
            })
            .collect();
    let devices = devices::list(&st, &user).await?;
    let hour = chrono::Utc::now().with_timezone(&user.tz).hour();
    html(HomePage {
        nav: Nav::new(&user, "home"),
        greeting: match hour {
            5..12 => "Good morning",
            12..18 => "Good afternoon",
            _ => "Good evening",
        },
        first_name: if user.name.trim().is_empty() {
            user.email.split('@').next()
        } else {
            user.name.split_whitespace().next()
        }
        .unwrap_or("there")
        .to_string(),
        counts: Counts { channels, favorites, later, playlists, favorite_videos, started, watched },
        recent,
        open: devices.iter().filter(|d| d.open).count(),
        devices,
        services: services_page::rows(&st, &user).await?,
        server: st.public_base(&headers),
    })
}
