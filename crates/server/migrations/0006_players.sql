-- Players (AGENTS.md "Playing on a TV", 2026-12-02): which devices take
-- videos from the others is a role per device, set on the device or on the
-- website. NULL: nobody decided yet; the app then sends its default (TVs
-- are players), and a device that already waits for videos (an older TV
-- app) becomes one the first time it does.
ALTER TABLE api_tokens ADD COLUMN player boolean;
