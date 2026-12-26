//! Subscriptions, Watch later, Playlists and History, one service at a time. Every
//! change here is a write with a new rev, so the person's devices pick it up
//! on their next sync.

use askama::Template;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use slopstream_core::services::{self, Service};
use slopstream_core::wire::{FAVORITES, Playlist, PlaylistItem, RowKey, Subscription, WatchLater, WatchState};

use super::session::WebUser;
use super::{Nav, Tab, html, is_htmx, service, tabs};
use crate::AppState;
use crate::error::{ApiError, WebError};
use crate::library::{self, WEB_DEVICE};
use crate::{feeds, youtube};

type Page = Result<Response, WebError>;

#[derive(Deserialize)]
pub struct ServiceQuery {
    service: Option<String>,
}

/// A row named by a form: its service and id (ids can hold `:`, so never
/// in the path).
#[derive(Deserialize)]
pub struct KeyForm {
    source: String,
    remote_id: String,
}

impl KeyForm {
    fn service(&self) -> Result<&'static Service, ApiError> {
        services::by_key(&self.source).ok_or(ApiError::NotFound)
    }
    fn key(&self) -> RowKey {
        RowKey::new(&self.source, &self.remote_id)
    }
}

pub struct SubRow {
    pub source: String,
    pub remote_id: String,
    pub name: String,
    pub avatar_url: Option<String>,
    pub favorite: bool,
    pub can_unfollow: bool,
    /// How fresh the server's list of this channel is; None before the first fetch.
    pub fetched: Option<String>,
    pub fetch_error: Option<String>,
}

impl SubRow {
    fn of(s: Subscription, svc: &Service) -> Self {
        SubRow {
            fetched: None,
            fetch_error: None,
            name: if s.name.is_empty() { s.remote_id.clone() } else { s.name },
            source: s.source,
            remote_id: s.remote_id,
            avatar_url: s.avatar_url,
            favorite: s.favorite,
            can_unfollow: svc.can_unsubscribe,
        }
    }
}

#[derive(Template)]
#[template(path = "subscriptions.html")]
struct SubscriptionsPage {
    nav: Nav,
    tabs: Vec<Tab>,
    service: &'static Service,
    rows: Vec<SubRow>,
    added: bool,
}

#[derive(Template)]
#[template(path = "sub_row.html")]
struct SubRowFragment {
    r: SubRow,
}

#[derive(Deserialize)]
pub struct SubsQuery {
    service: Option<String>,
    added: Option<String>,
}

pub async fn subscriptions(State(st): State<AppState>, user: WebUser, Query(q): Query<SubsQuery>) -> Page {
    let svc = service(q.service.as_deref());
    let rows = library::list::<Subscription>(&st.pool, user.id, svc.key, "favorite DESC, lower(name)").await?;
    let status = feeds::status_of(&st.pool, user.id, svc.key).await?;
    let rows = rows
        .into_iter()
        .map(|s| {
            let st = status.get(&s.remote_id).cloned();
            let mut r = SubRow::of(s, svc);
            if let Some((ok, err)) = st {
                r.fetched = ok.map(ago);
                r.fetch_error = err;
            }
            r
        })
        .collect();
    html(SubscriptionsPage {
        nav: Nav::new(&user, "subscriptions"),
        tabs: tabs(svc),
        service: svc,
        rows,
        added: q.added.is_some(),
    })
}

#[derive(Deserialize)]
pub struct FollowForm {
    source: String,
    channel: String,
}

pub async fn follow(State(st): State<AppState>, user: WebUser, Form(f): Form<FollowForm>) -> Page {
    let svc = services::by_key(&f.source).ok_or(ApiError::NotFound)?;
    if !svc.add_on_web {
        return Err(ApiError::bad(format!("{} channels are added in the app", svc.label)).into());
    }
    let ch = youtube::resolve(&st.yt_http, &st.youtube_base, &f.channel).await?;
    let sub = Subscription {
        source: svc.key.to_string(),
        remote_id: ch.id,
        name: ch.name,
        avatar_url: ch.avatar_url,
        favorite: false,
        added_at: 0,
        updated_at: 0,
        deleted_at: None,
        device_id: WEB_DEVICE.to_string(),
    };
    library::follow(&st.pool, user.id, sub).await?;
    st.changes.bump(user.id);
    st.feeds.wake.notify_one();
    Ok(Redirect::to(&format!("/subscriptions?service={}&added=1", svc.key)).into_response())
}

pub async fn favorite(State(st): State<AppState>, user: WebUser, headers: HeaderMap, Form(f): Form<KeyForm>) -> Page {
    let svc = f.service()?;
    let row = library::edit::<Subscription>(&st.pool, user.id, &f.key(), |r, _| r.favorite = !r.favorite).await?;
    st.changes.bump(user.id);
    if is_htmx(&headers) {
        let status = feeds::status_of(&st.pool, user.id, svc.key).await?;
        let mut r = SubRow::of(row, svc);
        if let Some((ok, err)) = status.get(&r.remote_id).cloned() {
            r.fetched = ok.map(ago);
            r.fetch_error = err;
        }
        return html(SubRowFragment { r });
    }
    Ok(Redirect::to(&format!("/subscriptions?service={}", svc.key)).into_response())
}

pub async fn unfollow(State(st): State<AppState>, user: WebUser, headers: HeaderMap, Form(f): Form<KeyForm>) -> Page {
    let svc = f.service()?;
    if !svc.can_unsubscribe {
        return Err(ApiError::bad(format!(
            "{} follows come from the account; unsubscribe on {}",
            svc.label, svc.label
        ))
        .into());
    }
    library::edit::<Subscription>(&st.pool, user.id, &f.key(), |r, now| r.deleted_at = Some(now)).await?;
    st.changes.bump(user.id);
    gone(&headers, "/subscriptions", svc)
}

pub(super) fn ago(t: chrono::DateTime<chrono::Utc>) -> String {
    let min = (chrono::Utc::now() - t).num_minutes();
    match min {
        ..1 => "just now".into(),
        1..60 => format!("{min} min ago"),
        60..1440 => format!("{} h ago", min / 60),
        1440..2880 => "yesterday".into(),
        2880..43200 => format!("{} days ago", min / 1440),
        _ => format!("{} months ago", min / 43200),
    }
}

/// Epoch milliseconds, as how long ago; empty when unknown (0).
pub(super) fn ago_ms(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    chrono::DateTime::from_timestamp_millis(ms).map(ago).unwrap_or_default()
}

/// HTMX removes the row with an empty swap; a plain form goes back.
fn gone(headers: &HeaderMap, page: &str, svc: &Service) -> Page {
    if is_htmx(headers) {
        return Ok("".into_response());
    }
    Ok(Redirect::to(&format!("{page}?service={}", svc.key)).into_response())
}

pub struct VideoRow {
    pub source: String,
    pub remote_id: String,
    pub title: String,
    pub channel: String,
    pub thumbnail_url: Option<String>,
    /// Watch later: published; History: last watched.
    pub when: String,
    /// History only.
    pub progress: Option<u8>,
    pub watched: bool,
}

pub struct ListHead {
    pub id: String,
    /// Favorite videos has no name to change and cannot be deleted.
    pub editable: bool,
}

#[derive(Template)]
#[template(path = "videos.html")]
struct VideosPage {
    nav: Nav,
    tabs: Vec<Tab>,
    service: &'static Service,
    /// `watch-later` or `history`: the actions' path.
    page: &'static str,
    /// The page's own path, for the service tabs.
    base: &'static str,
    heading: String,
    lede: &'static str,
    /// The empty state's icon (icons.html).
    icon: &'static str,
    empty: &'static str,
    remove_label: &'static str,
    /// A playlist's page: which one.
    list: Option<ListHead>,
    rows: Vec<VideoRow>,
}

pub async fn watch_later(State(st): State<AppState>, user: WebUser, Query(q): Query<ServiceQuery>) -> Page {
    let svc = service(q.service.as_deref());
    let rows = library::list::<WatchLater>(&st.pool, user.id, svc.key, "added_at DESC").await?;
    let rows = rows
        .into_iter()
        .map(|r| VideoRow {
            when: ago_ms(r.published_at),
            source: r.source,
            remote_id: r.remote_id,
            title: r.title,
            channel: r.channel_name,
            thumbnail_url: r.thumbnail_url,
            progress: None,
            watched: false,
        })
        .collect();
    html(VideosPage {
        nav: Nav::new(&user, "watch-later"),
        tabs: tabs(svc),
        service: svc,
        page: "watch-later",
        base: "/watch-later",
        heading: "Watch later".into(),
        lede: "Saved on any device, waiting on all of them. Clear out what you no longer want to see.",
        icon: "later",
        empty: "Nothing saved for later. Long-press a video in the app to add it.",
        remove_label: "Remove",
        list: None,
        rows,
    })
}

pub async fn history(State(st): State<AppState>, user: WebUser, Query(q): Query<ServiceQuery>) -> Page {
    let svc = service(q.service.as_deref());
    let rows = library::list::<WatchState>(&st.pool, user.id, svc.key, "updated_at DESC").await?;
    let rows = rows
        .into_iter()
        .map(|r| VideoRow {
            when: format!("watched {}", ago_ms(r.updated_at)),
            progress: (r.duration_ms > 0).then(|| ((r.position_ms.min(r.duration_ms) * 100) / r.duration_ms) as u8),
            watched: r.watched,
            title: r.title.unwrap_or_else(|| r.remote_id.clone()),
            channel: r.channel_name.unwrap_or_default(),
            thumbnail_url: r.thumbnail_url,
            source: r.source,
            remote_id: r.remote_id,
        })
        .collect();
    html(VideosPage {
        nav: Nav::new(&user, "history"),
        tabs: tabs(svc),
        service: svc,
        page: "history",
        base: "/history",
        heading: "History".into(),
        lede: "What you watched and how far you got, newest first. Forget one and every device shows it unwatched.",
        icon: "history",
        empty: "Nothing watched yet on a synced device.",
        remove_label: "Forget",
        list: None,
        rows,
    })
}

pub async fn remove_later(
    State(st): State<AppState>,
    user: WebUser,
    headers: HeaderMap,
    Form(f): Form<KeyForm>,
) -> Page {
    let svc = f.service()?;
    library::edit::<WatchLater>(&st.pool, user.id, &f.key(), |r, now| r.deleted_at = Some(now)).await?;
    st.changes.bump(user.id);
    gone(&headers, "/watch-later", svc)
}

/// Forgets the progress too: on every device the video looks unwatched.
pub async fn remove_history(
    State(st): State<AppState>,
    user: WebUser,
    headers: HeaderMap,
    Form(f): Form<KeyForm>,
) -> Page {
    let svc = f.service()?;
    library::edit::<WatchState>(&st.pool, user.id, &f.key(), |r, now| r.deleted_at = Some(now)).await?;
    st.changes.bump(user.id);
    gone(&headers, "/history", svc)
}

/// How the app names the built-in playlist too.
const FAVORITES_TITLE: &str = "Favorite videos";

pub struct ListCard {
    pub id: String,
    pub title: String,
    pub favorites: bool,
    pub videos: i64,
    pub thumbnail_url: Option<String>,
}

#[derive(Template)]
#[template(path = "playlists.html")]
struct PlaylistsPage {
    nav: Nav,
    tabs: Vec<Tab>,
    service: &'static Service,
    base: &'static str,
    lists: Vec<ListCard>,
}

/// Favorite videos first, then the person's own by name.
pub async fn playlists(State(st): State<AppState>, user: WebUser, Query(q): Query<ServiceQuery>) -> Page {
    let svc = service(q.service.as_deref());
    let mut held = library::playlist_summaries(&st.pool, user.id, svc.key).await?;
    let own = library::list::<Playlist>(&st.pool, user.id, svc.key, "lower(title), remote_id").await?;
    let lists = std::iter::once((FAVORITES.to_string(), FAVORITES_TITLE.to_string()))
        .chain(own.into_iter().map(|p| (p.remote_id, p.title)))
        .map(|(id, title)| {
            let s = held.remove(&id);
            ListCard {
                favorites: id == FAVORITES,
                videos: s.as_ref().map_or(0, |s| s.videos),
                thumbnail_url: s.and_then(|s| s.thumbnail_url),
                id,
                title,
            }
        })
        .collect();
    html(PlaylistsPage { nav: Nav::new(&user, "playlists"), tabs: tabs(svc), service: svc, base: "/playlists", lists })
}

pub async fn playlist(
    State(st): State<AppState>,
    user: WebUser,
    Path(id): Path<String>,
    Query(q): Query<ServiceQuery>,
) -> Page {
    let svc = service(q.service.as_deref());
    let heading = if id == FAVORITES {
        FAVORITES_TITLE.to_string()
    } else {
        library::playlist(&st.pool, user.id, svc.key, &id).await?.ok_or(ApiError::NotFound)?.title
    };
    let rows = library::playlist_items(&st.pool, user.id, svc.key, &id).await?;
    let rows = rows
        .into_iter()
        .map(|r| VideoRow {
            when: ago_ms(r.published_at),
            source: r.source,
            remote_id: r.remote_id,
            title: r.title,
            channel: r.channel_name,
            thumbnail_url: r.thumbnail_url,
            progress: None,
            watched: false,
        })
        .collect();
    html(VideosPage {
        nav: Nav::new(&user, "playlists"),
        tabs: tabs(svc),
        service: svc,
        page: "playlists",
        base: "/playlists",
        heading,
        lede: "Added last, shown first. Removing a video here removes it from this playlist on every device.",
        icon: if id == FAVORITES { "heart" } else { "playlist" },
        empty: "No videos yet. Long-press a video in the app and choose Save to playlist.",
        remove_label: "Remove from playlist",
        list: Some(ListHead { editable: id != FAVORITES, id }),
        rows,
    })
}

#[derive(Deserialize)]
pub struct NewPlaylistForm {
    source: String,
    title: String,
}

/// As the app limits it.
const MAX_TITLE: usize = 100;

fn playlist_title(title: &str) -> Result<&str, ApiError> {
    match title.trim() {
        "" => Err(ApiError::bad("Give the playlist a name")),
        t if t.chars().count() > MAX_TITLE => Err(ApiError::bad(format!("At most {MAX_TITLE} characters"))),
        t => Ok(t),
    }
}

pub async fn create_playlist(State(st): State<AppState>, user: WebUser, Form(f): Form<NewPlaylistForm>) -> Page {
    let svc = services::by_key(&f.source).ok_or(ApiError::NotFound)?;
    library::create_playlist(&st.pool, user.id, svc.key, playlist_title(&f.title)?).await?;
    st.changes.bump(user.id);
    Ok(Redirect::to(&format!("/playlists?service={}", svc.key)).into_response())
}

#[derive(Deserialize)]
pub struct RenameForm {
    #[serde(flatten)]
    key: KeyForm,
    title: String,
}

pub async fn rename_playlist(State(st): State<AppState>, user: WebUser, Form(f): Form<RenameForm>) -> Page {
    let svc = f.key.service()?;
    let title = playlist_title(&f.title)?;
    let row = library::edit::<Playlist>(&st.pool, user.id, &f.key.key(), |r, _| r.title = title.to_string()).await?;
    st.changes.bump(user.id);
    Ok(Redirect::to(&format!("/playlists/{}?service={}", row.remote_id, svc.key)).into_response())
}

/// Its videos keep their rows: they show nowhere without the playlist.
pub async fn delete_playlist(State(st): State<AppState>, user: WebUser, Form(f): Form<KeyForm>) -> Page {
    let svc = f.service()?;
    library::edit::<Playlist>(&st.pool, user.id, &f.key(), |r, now| r.deleted_at = Some(now)).await?;
    st.changes.bump(user.id);
    Ok(Redirect::to(&format!("/playlists?service={}", svc.key)).into_response())
}

#[derive(Deserialize)]
pub struct PlaylistItemForm {
    #[serde(flatten)]
    key: KeyForm,
    playlist_id: String,
}

pub async fn remove_from_playlist(
    State(st): State<AppState>,
    user: WebUser,
    headers: HeaderMap,
    Form(f): Form<PlaylistItemForm>,
) -> Page {
    let svc = f.key.service()?;
    let key = RowKey::item(&f.key.source, &f.playlist_id, &f.key.remote_id);
    library::edit::<PlaylistItem>(&st.pool, user.id, &key, |r, now| r.deleted_at = Some(now)).await?;
    st.changes.bump(user.id);
    gone(&headers, "/playlists", svc)
}
