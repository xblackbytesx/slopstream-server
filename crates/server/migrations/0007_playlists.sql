-- Playlists a person made, per service, and the videos in them. Same rules as
-- the other library tables (0002): rows are never hard-deleted, every write
-- takes the next sync_rev.

CREATE TABLE playlists (
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    source     text NOT NULL,
    remote_id  text NOT NULL,
    title      text NOT NULL,
    added_at   bigint NOT NULL,
    updated_at bigint NOT NULL,
    deleted_at bigint,
    device_id  text NOT NULL,
    rev        bigint NOT NULL,
    PRIMARY KEY (user_id, source, remote_id)
);
CREATE INDEX playlists_rev ON playlists (user_id, rev);

-- `playlist_id`: playlists.remote_id, or 'favorites' (Favorite videos), which
-- has no row of its own. No foreign key: an item can arrive before its
-- playlist, and the items of a deleted playlist stay.
CREATE TABLE playlist_items (
    user_id       uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    source        text NOT NULL,
    playlist_id   text NOT NULL,
    remote_id     text NOT NULL,
    title         text NOT NULL,
    channel_id    text NOT NULL,
    channel_name  text NOT NULL,
    thumbnail_url text,
    duration_sec  bigint,
    published_at  bigint NOT NULL,
    kind          text NOT NULL,
    added_at      bigint NOT NULL,
    updated_at    bigint NOT NULL,
    deleted_at    bigint,
    device_id     text NOT NULL,
    rev           bigint NOT NULL,
    PRIMARY KEY (user_id, source, playlist_id, remote_id)
);
CREATE INDEX playlist_items_rev ON playlist_items (user_id, rev);
